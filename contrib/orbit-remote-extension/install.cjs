// Run via node -e before pi starts. Read exactly the advertised byte count:
// the next byte on this same SSH channel may already be the first RPC request.
const fs = require('node:fs');
const path = require('node:path');
const [dir, length] = process.argv.slice(1);
const bytes = Buffer.alloc(Number(length));
for (let offset = 0; offset < bytes.length;) {
  const count = fs.readSync(0, bytes, offset, bytes.length - offset);
  if (!count) throw new Error('Truncated Orbit extension bundle');
  offset += count;
}
const files = JSON.parse(bytes.toString('utf8'));
fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
const staging = fs.mkdtempSync(path.join(dir, '.install-'));
const assets = path.join(dir, 'assets');
try {
  for (const [extension, entries] of files) {
    if (!['title', 'quota', 'subagents', 'review', 'ask'].includes(extension)) throw new Error('Invalid extension');
    fs.mkdirSync(path.join(staging, extension));
    for (const [name, source] of entries) {
      if (!/^[a-z]+\.(js|json)$/.test(name)) throw new Error('Invalid asset name');
      fs.writeFileSync(path.join(staging, extension, name), source, { flag: 'wx' });
    }
  }
  // Another connection may have published this same version first.
  try {
    fs.renameSync(staging, assets);
  } catch (error) {
    if (!['EEXIST', 'ENOTEMPTY'].includes(error.code)) throw error;
    for (const [extension, entries] of files) {
      for (const [name, source] of entries) {
        if (fs.readFileSync(path.join(assets, extension, name), 'utf8') !== source) {
          throw new Error('Orbit extension version mismatch');
        }
      }
    }
  }
} finally {
  fs.rmSync(staging, { recursive: true, force: true });
}
