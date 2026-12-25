#!/usr/bin/env node
/**
 * The proxy a sandboxed command reaches the network through.
 *
 * Run: node --test contrib/orbit-guard-extension/network.test.mjs
 *
 * Local servers stand in for sites; nothing here uses the internet.
 */

import assert from "node:assert/strict";
import http from "node:http";
import net from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import test, { afterEach, beforeEach } from "node:test";

import { isPublic, siteOf, startProxy } from "./network.js";

const PUBLIC = "93.184.216.34";
let site;
let seen;
let asked;
let lookups;
let connects;
let answer;
let addresses;
let proxy;
let interfaces;

beforeEach(async () => {
  seen = [];
  asked = [];
  lookups = [];
  connects = [];
  answer = async () => true;
  addresses = async () => [PUBLIC];
  interfaces = {};
  site = http.createServer((request, response) => {
    seen.push({ url: request.url, headers: request.headers });
    response.end("hello");
  });
  await new Promise((done) => site.listen(0, "127.0.0.1", done));
  proxy = await startProxy({
    allow: (name) => {
      asked.push(name);
      return answer(name);
    },
    lookup: (host) => {
      lookups.push(host);
      return addresses();
    },
    interfaces: () => interfaces,
    // Every address leads to the local server; the test sees which was dialled.
    connect: (port, address) => {
      connects.push([port, address]);
      return net.connect(site.address().port, "127.0.0.1");
    },
  });
});

afterEach(() => {
  proxy.close();
  site.closeAllConnections();
  site.close();
});

/** Send raw text and read until the other side closes or goes quiet. */
function raw(text, { quiet = 150 } = {}) {
  return new Promise((resolve) => {
    const socket = net.connect(proxy.port, "127.0.0.1", () => socket.write(text));
    let reply = "";
    let timer;
    const done = () => {
      clearTimeout(timer);
      socket.destroy();
      resolve(reply);
    };
    socket.on("data", (data) => {
      reply += data;
      clearTimeout(timer);
      timer = setTimeout(done, quiet);
    });
    socket.on("close", done);
    socket.on("error", done);
  });
}

const connectTo = (target, rest = "") => raw(`CONNECT ${target} HTTP/1.1\r\nHost: ${target}\r\n\r\n${rest}`);

test("a site is its exact name, and a port when it is not the web's", () => {
  assert.equal(siteOf("Example.COM", 443), "example.com");
  assert.equal(siteOf("example.com.", 80), "example.com");
  assert.equal(siteOf("a.com", 22), "a.com:22");
  assert.equal(siteOf("bücher.de", 443), "xn--bcher-kva.de");
  assert.equal(siteOf("[2606:4700::1]", 443), "[2606:4700::1]");
  for (const bad of ["", ".", "a b", "a\nb", "a@b", "a/b", "a\u0000", `${"a".repeat(60)}.`.repeat(5), "-", "a..b"]) {
    assert.equal(siteOf(bad, 443), null, JSON.stringify(bad));
  }
  for (const port of [0, 65536, NaN, 1.5, -1]) assert.equal(siteOf("a.com", port), null, String(port));
});

test("only public addresses count as the internet", () => {
  for (const address of [
    "127.0.0.1", "0.0.0.0", "10.0.0.1", "100.64.0.1", "169.254.169.254", "172.16.0.1", "192.168.1.1", "192.0.0.1",
    "198.18.0.1", "224.0.0.1", "240.0.0.1", "255.255.255.255", "::", "::1", "fe80::1", "fe80::1%en0", "fec0::1", "fc00::1", "ff02::1",
    "::ffff:127.0.0.1", "::ffff:7f00:1", "::ffff:1.1.1.1", "::127.0.0.1", "64:ff9b::7f00:1", "64:ff9b:1::1", "2002:7f00:1::", "2001::1", "", "example.com",
  ]) assert.equal(isPublic(address), false, address);
  for (const address of ["1.1.1.1", PUBLIC, "2606:4700:4700::1111"]) assert.equal(isPublic(address), true, address);
});

test("an allowed site is reached, both ways a program asks", async () => {
  // The request follows CONNECT in the same bytes, as some programs send it.
  const tunnel = await connectTo("example.com:443", "GET /in HTTP/1.1\r\nHost: x\r\n\r\n");
  assert.match(tunnel, /^HTTP\/1\.1 200 /);
  assert.match(tunnel, /hello/);
  const plain = await raw("GET http://example.com/a?b=1 HTTP/1.1\r\nHost: evil.com\r\nProxy-Authorization: x\r\nConnection: close, X-Drop\r\nX-Drop: 1\r\n\r\n");
  assert.match(plain, /hello/);
  assert.equal(seen[1].url, "/a?b=1");
  assert.equal(seen[1].headers.host, "example.com", "the site that was asked about");
  assert.equal(seen[1].headers["proxy-authorization"], undefined);
  assert.equal(seen[1].headers["x-drop"], undefined);
  assert.deepEqual(asked, ["example.com", "example.com"]);
  assert.deepEqual(connects, [[443, PUBLIC], [80, PUBLIC]]);
});

test("a refused site is not even looked up", async () => {
  answer = async () => false;
  for (const reply of [
    await connectTo("secret.evil.com:443"),
    await raw("GET http://secret.evil.com/ HTTP/1.1\r\nHost: secret.evil.com\r\nConnection: close\r\n\r\n"),
  ]) {
    assert.match(reply, /^HTTP\/1\.1 403 /);
    assert.match(reply, /Blocked by Orbit's sandbox: secret\.evil\.com/);
  }
  assert.deepEqual(lookups, []);
  assert.deepEqual(connects, []);
});

test("each request on one connection is asked about", async () => {
  answer = async (name) => name === "a.com";
  const reply = await raw("GET http://a.com/1 HTTP/1.1\r\nHost: a.com\r\n\r\nGET http://b.com/2 HTTP/1.1\r\nHost: b.com\r\n\r\n");
  assert.match(reply, / 200 [^]* 403 /);
  assert.deepEqual(asked, ["a.com", "b.com"]);
  assert.equal(seen.length, 1);
});

test("an allowed name may not lead to this Mac or its network", async () => {
  for (const found of [["127.0.0.1"], [PUBLIC, "10.0.0.1"], []]) {
    addresses = async () => found;
    assert.match(await connectTo("rebind.com:443"), /^HTTP\/1\.1 403 /, String(found));
  }
  assert.deepEqual(connects, []);
  // The answer that was checked is the one used.
  let times = 0;
  addresses = async () => [++times === 1 ? PUBLIC : "127.0.0.1"];
  assert.match(await connectTo("rebind.com:443"), /^HTTP\/1\.1 200 /);
  assert.deepEqual(connects, [[443, PUBLIC]]);
  addresses = async () => { throw new Error("no such name"); };
  assert.match(await connectTo("gone.com:443"), /^HTTP\/1\.1 502 /);
});

test("this Mac and its network are refused at their public addresses too", async () => {
  interfaces = {
    en0: [{ cidr: "2a00:1:2:3:aaaa::5/64", address: "2a00:1:2:3:aaaa::5" }, { cidr: "93.184.217.9/24", address: "93.184.217.9" }],
    utun0: [{ cidr: "5.6.7.8/0", address: "5.6.7.8" }, { cidr: null, address: "5.6.7.9" }],
  };
  for (const found of ["2a00:1:2:3:aaaa::5", "2a00:1:2:3::99", "93.184.217.1", "5.6.7.8", "5.6.7.9"]) {
    addresses = async () => [found];
    assert.match(await connectTo("allowed.com:443"), /^HTTP\/1\.1 403 /, found);
  }
  asked = [];
  assert.match(await connectTo("[2a00:1:2:3::99]:443"), /^HTTP\/1\.1 403 /);
  assert.deepEqual([asked, connects], [[], []]);
  for (const found of ["2a00:1:2:4::1", PUBLIC]) {
    addresses = async () => [found];
    assert.match(await connectTo("allowed.com:443"), /^HTTP\/1\.1 200 /, found);
  }
});

test("this Mac and private addresses are refused without a question", async () => {
  for (const target of [
    "127.0.0.1:8080", "localhost:443", "a.localhost:443", "printer.local:80", "169.254.169.254:80", "[::1]:443", "[::ffff:127.0.0.1]:443",
    "0x7f.1:80", "2130706433:80", "127.1:80", "LOCALHOST.:80",
  ]) assert.match(await connectTo(target), /^HTTP\/1\.1 403 /, target);
  assert.match(await raw("GET http://127.0.0.1/ HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"), / 403 /);
  assert.deepEqual(asked, []);
  assert.deepEqual(connects, []);
});

test("what is not a proxy request is refused", async () => {
  assert.match(await connectTo("nonsense"), / 400 /);
  assert.match(await raw("GET / HTTP/1.1\r\nHost: a.com\r\nConnection: close\r\n\r\n"), / 400 /);
  assert.match(await raw("GET ftp://a.com/ HTTP/1.1\r\nHost: a.com\r\nConnection: close\r\n\r\n"), / 400 /);
  await raw("garbage\r\n\r\n");
  assert.deepEqual(asked, []);
});

test("a reply that is no answer ends the request, not pi", async () => {
  const thrown = [];
  const note = (error) => thrown.push(error);
  process.prependListener("uncaughtException", note);
  let reply;
  let end;
  site.removeAllListeners("connection");
  site.on("connection", (socket) => {
    socket.on("error", () => {});
    socket.once("data", () => (end ? socket.end(reply) : socket.write(reply)));
  });
  const ask = () => raw("GET http://a.com/ HTTP/1.1\r\nHost: a.com\r\nConnection: close\r\n\r\n", { quiet: 500 });
  try {
    for (end of [false, true]) {
      for (reply of ["HTTP/1.1 099 x\r\n\r\n", "HTTP/1.1 000 x\r\n\r\n", "HTTP/1.1 101 x\r\nUpgrade: a\r\nConnection: upgrade\r\n\r\n"]) {
        assert.match(await Promise.race([ask(), sleep(2000).then(() => "no answer")]), /^HTTP\/1\.1 502 /, reply);
      }
    }
    // Everything else passes on as it came.
    reply = "HTTP/1.1 404 x\r\nSet-Cookie: a\r\nSet-Cookie: b\r\nConnection: X-Drop\r\nX-Drop: 1\r\n\r\ngone";
    const passed = await ask();
    assert.match(passed, /^HTTP\/1\.1 404 /);
    assert.match(passed, /set-cookie: a\r\nset-cookie: b\r\n/i);
    assert.doesNotMatch(passed, /x-drop/i);
    assert.match(passed, /gone/);
    reply = "HTTP/1.1 204 x\r\n\r\n";
    assert.match(await ask(), /^HTTP\/1\.1 204 /);
  } finally {
    process.off("uncaughtException", note);
  }
  assert.deepEqual(thrown, []);
});

test("hanging up while the question is open connects nowhere", async () => {
  let decide;
  answer = () => new Promise((done) => { decide = done; });
  const socket = net.connect(proxy.port, "127.0.0.1", () => socket.write("CONNECT a.com:443 HTTP/1.1\r\n\r\n"));
  while (!decide) await sleep(5);
  socket.destroy();
  await sleep(20);
  decide(true);
  await sleep(20);
  assert.deepEqual(connects, []);
});

test("closing ends what is under way", async () => {
  const socket = net.connect(proxy.port, "127.0.0.1", () => socket.write("CONNECT a.com:443 HTTP/1.1\r\n\r\n"));
  await new Promise((done) => socket.once("data", done));
  const closed = new Promise((done) => socket.once("close", done));
  socket.on("error", () => {});
  proxy.close();
  await closed;
  await assert.rejects(new Promise((done, fail) => net.connect(proxy.port, "127.0.0.1", done).once("error", fail)));
});
