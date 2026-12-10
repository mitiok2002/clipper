#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 <version>" >&2
  echo "Example: $0 0.9.0" >&2
}

if [[ $# -ne 1 ]]; then
  usage
  exit 1
fi

VERSION="$1"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "Error: invalid version '$VERSION' (expected semver like 0.9.0 or 0.9.0-beta.1)" >&2
  usage
  exit 1
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

node - "$ROOT" "$VERSION" <<'EOF'
const fs = require('fs');
const path = require('path');

const [root, version] = process.argv.slice(2);

function updateJsonVersion(relPath) {
  const filePath = path.join(root, relPath);
  const raw = fs.readFileSync(filePath, 'utf8');
  let matches = 0;
  const updated = raw.replace(/^(\s*"version"\s*:\s*")[^"]*(")/m, (_, p1, p2) => {
    matches += 1;
    return `${p1}${version}${p2}`;
  });
  if (matches !== 1) {
    throw new Error(`Expected exactly 1 "version" field in ${relPath}, found ${matches}`);
  }
  fs.writeFileSync(filePath, updated, 'utf8');
}

function updateCargoPackageVersion(relPath) {
  const filePath = path.join(root, relPath);
  const raw = fs.readFileSync(filePath, 'utf8');
  const newline = raw.includes('\r\n') ? '\r\n' : '\n';
  const hasTrailingNewline = raw.endsWith('\n');
  const lines = raw.split(/\r?\n/);
  if (hasTrailingNewline) {
    lines.pop();
  }

  let inPackage = false;
  let updatedCount = 0;
  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim();
    if (/^\[.*\]$/.test(trimmed)) {
      inPackage = trimmed === '[package]';
      continue;
    }
    if (inPackage && /^version\s*=\s*"[^"]*"/.test(trimmed)) {
      lines[i] = lines[i].replace(/^(version\s*=\s*")[^"]*(")/, `$1${version}$2`);
      updatedCount += 1;
      break;
    }
  }

  if (updatedCount !== 1) {
    throw new Error(`Expected [package] version line in ${relPath}`);
  }

  const out = lines.join(newline) + (hasTrailingNewline ? newline : '');
  fs.writeFileSync(filePath, out, 'utf8');
}

function writeDownloadsJson(relPath) {
  const filePath = path.join(root, relPath);
  const tag = `v${version}`;
  const baseUrl = `https://github.com/mitiok2002/clipper/releases/download/${tag}`;
  const payload = {
    version,
    tag,
    assets: {
      exe: `${baseUrl}/Clipper_${version}_x64-setup.exe`,
      msi: `${baseUrl}/Clipper_${version}_x64_en-US.msi`,
      'dmg-arm': `${baseUrl}/Clipper_${version}_aarch64.dmg`,
      'dmg-intel': `${baseUrl}/Clipper_${version}_x64.dmg`,
      apk: `${baseUrl}/Clipper_${version}_android-arm64.apk`,
    },
  };
  fs.writeFileSync(filePath, JSON.stringify(payload, null, 2) + '\n', 'utf8');
}

updateJsonVersion('clipper-app/package.json');
updateJsonVersion('clipper-app/src-tauri/tauri.conf.json');
updateCargoPackageVersion('clipper-app/src-tauri/Cargo.toml');
writeDownloadsJson('website/downloads.json');
EOF

CARGO_BIN="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
if [[ ! -x "$CARGO_BIN" ]]; then
  echo "Error: cargo binary not found in PATH or at $HOME/.cargo/bin/cargo" >&2
  exit 1
fi

"$CARGO_BIN" metadata --manifest-path "$ROOT/clipper-app/src-tauri/Cargo.toml" --format-version 1 > /dev/null

echo "Updated version to $VERSION:"
echo "  - clipper-app/package.json"
echo "  - clipper-app/src-tauri/Cargo.toml"
echo "  - clipper-app/src-tauri/tauri.conf.json"
echo "  - website/downloads.json"
echo "  - Cargo.lock"
