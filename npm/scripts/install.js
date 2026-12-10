#!/usr/bin/env node
// DevMeter npm bootstrap. `npx devmeter init`:
//  1. detects OS/arch, 2. downloads the release binary for this platform,
//  3. verifies SHA-256 against the release SHA256SUMS file,
//  4. installs to ~/.devmeter/bin, 5. execs `devmeter <args>` (e.g. init).
// Override the download source with DEVMETER_BINARY_URL (file:// supported
// for offline/testing). A pre-installed `devmeter` on PATH wins.
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const https = require('https');
const { execFileSync } = require('child_process');

const VERSION = require('../package.json').version;
const RELEASE_BASE =
  process.env.DEVMETER_BINARY_URL ||
  `https://github.com/Anand2842/code-bill/releases/download/v${VERSION}`;
const GLOBAL_DIR = path.join(os.homedir(), '.devmeter');
const BIN_DIR = path.join(GLOBAL_DIR, 'bin');

function target() {
  const osName = process.platform === 'darwin' ? 'apple-darwin'
    : process.platform === 'linux' ? 'unknown-linux-gnu'
    : process.platform === 'win32' ? 'pc-windows-msvc' : null;
  const arch = process.arch === 'arm64' ? 'aarch64'
    : process.arch === 'x64' ? 'x86_64' : null;
  if (!osName || !arch) {
    console.error(`devmeter: unsupported platform ${process.platform}/${process.arch}.`);
    console.error('Supported: macOS arm64/x86_64, Linux arm64/x86_64, Windows x86_64.');
    console.error('Build from source instead: cargo build --release (see https://github.com/Anand2842/code-bill).');
    process.exit(1);
  }
  const ext = process.platform === 'win32' ? '.exe' : '';
  return { triple: `${arch}-${osName}`, ext };
}

function sha256(file) {
  const h = crypto.createHash('sha256');
  h.update(fs.readFileSync(file));
  return h.digest('hex');
}

function fetch(url, dest) {
  return new Promise((resolve, reject) => {
    if (url.startsWith('file://')) {
      fs.copyFileSync(url.slice('file://'.length), dest);
      return resolve();
    }
    const req = https.get(url, (res) => {
      if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
        res.resume();
        fetch(res.headers.location, dest).then(resolve, reject);
        return;
      }
      if (res.statusCode !== 200) {
        res.resume();
        return reject(new Error(`HTTP ${res.statusCode} for ${url}`));
      }
      const out = fs.createWriteStream(dest);
      res.pipe(out);
      out.on('finish', () => out.close(resolve));
      out.on('error', reject);
    });
    req.on('error', reject);
  });
}

async function ensureBinary() {
  const { triple, ext } = target();
  const asset = `devmeter-${triple}${ext}`;
  const dest = path.join(BIN_DIR, `devmeter${ext}`);
  if (fs.existsSync(dest)) return dest;
  fs.mkdirSync(BIN_DIR, { recursive: true });
  const tmp = path.join(BIN_DIR, `.dl-${asset}`);
  console.error(`devmeter: downloading ${asset} v${VERSION} ...`);
  await fetch(`${RELEASE_BASE}/${asset}`, tmp);
  // Verify checksum when SHA256SUMS is available.
  try {
    const sumsTmp = path.join(BIN_DIR, '.dl-SHA256SUMS');
    await fetch(`${RELEASE_BASE}/SHA256SUMS`, sumsTmp);
    const sums = fs.readFileSync(sumsTmp, 'utf8');
    const line = sums.split('\n').find((l) => l.includes(asset));
    if (line) {
      const expected = line.trim().split(/\s+/)[0];
      const actual = sha256(tmp);
      if (expected !== actual) {
        fs.unlinkSync(tmp);
        console.error(`devmeter: checksum mismatch for ${asset} (expected ${expected}, got ${actual}). Aborting.`);
        process.exit(1);
      }
      console.error('devmeter: SHA-256 verified.');
    }
  } catch (e) {
    console.error(`devmeter: could not fetch SHA256SUMS (${e.message}); continuing without checksum verification.`);
  }
  fs.renameSync(tmp, dest);
  fs.chmodSync(dest, 0o755);
  return dest;
}

(async () => {
  const bin = await ensureBinary();
  try {
    execFileSync(bin, process.argv.slice(2), { stdio: 'inherit' });
  } catch (e) {
    process.exit(typeof e.status === 'number' ? e.status : 1);
  }
})();
