/**
 * The one way out to the network for a sandboxed command: a proxy on this Mac
 * that asks before each site. The sandbox lets the command reach this port and
 * nothing else, so a program that ignores it has no network.
 *
 * It knows the name a program asked for, not what goes through: HTTPS stays
 * encrypted. Who is asked, and what they said before, is `approvals.js`.
 */
import dns from "node:dns/promises";
import http from "node:http";
import net from "node:net";
import os from "node:os";

const CONNECT_TIMEOUT_MS = 10_000;
/** What a program may send before it is answered. */
const MAX_EARLY = 1024 * 1024;

const PRIVATE_V4 = new net.BlockList();
for (const [address, bits] of [
  ["0.0.0.0", 8], ["10.0.0.0", 8], ["100.64.0.0", 10], ["127.0.0.0", 8], ["169.254.0.0", 16], ["172.16.0.0", 12],
  ["192.0.0.0", 24], ["192.168.0.0", 16], ["198.18.0.0", 15], ["224.0.0.0", 3],
]) PRIVATE_V4.addSubnet(address, bits, "ipv4");

// Everything the internet uses is in 2000::/3. Teredo and 6to4 hold an IPv4
// address inside, which could be a private one.
const GLOBAL_V6 = new net.BlockList();
GLOBAL_V6.addSubnet("2000::", 3, "ipv6");
const SPECIAL_V6 = new net.BlockList();
for (const [address, bits] of [["2001::", 23], ["2001:db8::", 32], ["2002::", 16]]) SPECIAL_V6.addSubnet(address, bits, "ipv6");

/** Whether `address` is on the internet, not this Mac or a network around it. */
export function isPublic(address) {
  if (net.isIPv4(address)) return !PRIVATE_V4.check(address, "ipv4");
  if (!net.isIPv6(address) || address.includes("%")) return false;
  return GLOBAL_V6.check(address, "ipv6") && !SPECIAL_V6.check(address, "ipv6");
}

/**
 * The addresses of this Mac and of the networks it is in. IPv6 gives every
 * machine a public address, so being public does not make one somebody else's.
 */
function ownNetworks(interfaces) {
  const own = new net.BlockList();
  for (const { address, cidr } of Object.values(interfaces).flat()) {
    const family = net.isIPv4(address) ? "ipv4" : "ipv6";
    if (!net.isIP(address)) continue;
    own.addAddress(address, family);
    // A VPN may claim nearly everything as its network.
    const bits = Number(cidr?.split("/")[1]);
    if (bits >= (family === "ipv4" ? 8 : 32)) own.addSubnet(address, bits, family);
  }
  return own;
}

const LABEL = "[a-z0-9_]([a-z0-9_-]*[a-z0-9_])?";
const NAME = new RegExp(`^${LABEL}(\\.${LABEL})*$`);

/** `host` in the plain form every spelling of it shares, or `null`. */
function hostName(host) {
  // What would end the host part of a URL, or hide in it.
  if (/[\s\p{Cc}@/\\?#%]/u.test(host)) return null;
  let name;
  try {
    name = new URL(`http://${host}/`).hostname.replace(/\.$/, "");
  } catch {
    return null;
  }
  if (name.startsWith("[")) return name;
  return name.length <= 253 && NAME.test(name) ? name : null;
}

/**
 * What the person is asked about and what is remembered: the exact name, with
 * the port unless it is one of the web's two. `null` if it names nothing.
 */
export function siteOf(host, port) {
  const name = /:\d*$/.test(host) && !host.endsWith("]") ? null : hostName(host);
  if (name === null || !Number.isInteger(port) || port < 1 || port > 65535) return null;
  return port === 80 || port === 443 ? name : `${name}:${port}`;
}

/** Whether a name or address can only be this Mac or a network around it. */
function isLocal(name, isOutside) {
  const address = name.replace(/^\[|\]$/g, "");
  if (net.isIP(address)) return !isOutside(address);
  return /(^|\.)(localhost|local)$/.test(name);
}

const PER_CONNECTION = ["connection", "keep-alive", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade"];

/** Headers without those meant only for the connection they came on. */
function forwarded(headers) {
  const named = String(headers.connection ?? "").toLowerCase().split(",").map((name) => name.trim());
  return Object.fromEntries(Object.entries(headers).filter(([name]) =>
    !PER_CONNECTION.includes(name) && !named.includes(name) && (!name.startsWith("proxy-") || name === "proxy-authenticate")));
}

const systemLookup = async (host) => (await dns.lookup(host, { all: true })).map((found) => found.address);

/**
 * Start a proxy for one command. `allow(site)` answers whether it may be
 * reached; `onBlocked(site, local)` hears of each one that was not, with
 * whether that is because it is no internet site.
 */
export async function startProxy({
  allow,
  onBlocked = () => {},
  lookup = systemLookup,
  interfaces = os.networkInterfaces,
  connect = (port, address) => net.connect(port, address),
}) {
  const sockets = new Set();
  let closed = false;
  // Asked each time: a Mac changes networks while a command runs.
  const isOutside = (address) =>
    isPublic(address) && !ownNetworks(interfaces()).check(address, net.isIPv4(address) ? "ipv4" : "ipv6");
  const track = (socket) => {
    sockets.add(socket);
    socket.on("error", () => socket.destroy());
    socket.once("close", () => sockets.delete(socket));
    if (closed) socket.destroy();
    return socket;
  };

  /** Connect to one of the addresses that were checked, in turn. */
  async function dial(port, addresses) {
    for (const address of addresses) {
      const socket = track(connect(port, address));
      const ok = await new Promise((resolve) => {
        const timer = setTimeout(() => resolve(false), CONNECT_TIMEOUT_MS);
        socket.once("connect", () => { clearTimeout(timer); resolve(true); });
        socket.once("close", () => { clearTimeout(timer); resolve(false); });
      });
      if (ok) return socket;
      socket.destroy();
      if (closed) break;
    }
    return null;
  }

  /** A connection to the site, or `{ status, text }` saying why there is none. */
  async function open(host, port, client) {
    const site = siteOf(host, port);
    if (site === null) return { status: 400, text: "Not a site Orbit's sandbox can reach" };
    const refuse = (local) => {
      onBlocked(site, local);
      return { status: 403, text: `Blocked by Orbit's sandbox: ${site}${local ? " is on this Mac or its network" : ""}` };
    };
    const name = hostName(host);
    if (isLocal(name, isOutside)) return refuse(true);
    if (!(await allow(site))) return refuse(false);
    if (client.destroyed) return { status: 499, text: "" };
    // Only now: looking a name up already tells its owner something.
    const literal = name.replace(/^\[|\]$/g, "");
    let addresses;
    try {
      addresses = net.isIP(literal) ? [literal] : await lookup(name);
    } catch {
      return { status: 502, text: `Could not find ${site}` };
    }
    if (addresses.length === 0 || !addresses.every(isOutside)) return refuse(true);
    if (client.destroyed) return { status: 499, text: "" };
    const socket = await dial(port, addresses);
    return socket ? { socket, site } : { status: 502, text: `Could not connect to ${site}` };
  }

  async function plain(request, response) {
    let url;
    try {
      url = new URL(request.url);
    } catch {
      // Not a full address, so not meant for a proxy.
    }
    const answer = url?.protocol === "http:"
      ? await open(url.hostname, Number(url.port || 80), request.socket)
      : { status: 400, text: "Not a request for a proxy" };
    if (!answer.socket) {
      response.writeHead(answer.status, { "content-type": "text/plain" }).end(`${answer.text}\n`);
      return;
    }
    const upstream = http.request({
      method: request.method,
      path: `${url.pathname}${url.search}`,
      headers: { ...forwarded(request.headers), host: url.host },
      // With any `agent`, even `false`, node ignores this and dials by itself.
      createConnection: () => answer.socket,
    });
    const fail = () => (response.headersSent ? response.destroy() : response.writeHead(502).end());
    upstream.on("response", (reply) => {
      reply.on("error", () => response.destroy());
      // Node throws at a status below 100, and here that would end pi.
      if (!(reply.statusCode >= 200 && reply.statusCode <= 999)) {
        fail();
        return;
      }
      response.statusCode = reply.statusCode;
      response.setHeaders(new Map(Object.entries(forwarded(reply.headers))));
      response.flushHeaders();
      reply.pipe(response);
    });
    // Nobody asked for one: `upgrade` is not passed on.
    upstream.on("upgrade", (_reply, socket) => {
      socket.destroy();
      fail();
    });
    upstream.on("error", fail);
    response.once("close", () => answer.socket.destroy());
    request.pipe(upstream);
  }

  async function tunnel(request, client, head) {
    const [, host, port] = /^(.+):(\d+)$/.exec(request.url) ?? [];
    // Keep reading while the person decides: only so is a hang-up noticed.
    const early = [head];
    let size = head.length;
    const keep = (data) => {
      early.push(data);
      size += data.length;
      if (size > MAX_EARLY) client.destroy();
    };
    const leave = () => client.destroy();
    client.on("data", keep).once("end", leave);
    const answer = host ? await open(host, Number(port), client) : { status: 400, text: "Not a request for a proxy" };
    client.off("data", keep).off("end", leave);
    if (!answer.socket) {
      client.end(`HTTP/1.1 ${answer.status} ${http.STATUS_CODES[answer.status] ?? "Closed"}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n${answer.text}\n`);
      return;
    }
    const { socket } = answer;
    client.write("HTTP/1.1 200 Connection Established\r\n\r\n");
    for (const data of early) socket.write(data);
    client.pipe(socket).pipe(client);
    client.once("close", () => socket.destroy());
    socket.once("close", () => client.destroy());
  }

  const server = http.createServer((request, response) => {
    plain(request, response).catch(() => response.destroy());
  });
  server.on("connection", track);
  server.on("connect", (request, client, head) => {
    tunnel(request, client, head).catch(() => client.destroy());
  });
  server.on("clientError", (_error, socket) => socket.destroy());
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  return {
    port: server.address().port,
    close() {
      closed = true;
      server.close();
      for (const socket of sockets) socket.destroy();
    },
  };
}
