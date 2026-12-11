#!/usr/bin/env node

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_REPO = 'mitiok2002/clipper';
const DEFAULT_CHANGELOG = 'CHANGELOG.md';
const DEFAULT_OUT = 'latest.json';

/**
 * Parse CLI arguments into an options object.
 * @param {string[]} argv
 */
export function parseArgs(argv) {
  const opts = {
    tag: '',
    repo: DEFAULT_REPO,
    changelog: DEFAULT_CHANGELOG,
    out: DEFAULT_OUT,
    upload: false,
    selfTest: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    switch (arg) {
      case '--tag':
        opts.tag = requireValue(argv, ++i, '--tag');
        break;
      case '--repo':
        opts.repo = requireValue(argv, ++i, '--repo');
        break;
      case '--changelog':
        opts.changelog = requireValue(argv, ++i, '--changelog');
        break;
      case '--out':
        opts.out = requireValue(argv, ++i, '--out');
        break;
      case '--upload':
        opts.upload = true;
        break;
      case '--self-test':
        opts.selfTest = true;
        break;
      case '-h':
      case '--help':
        opts.help = true;
        break;
      default:
        throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return opts;
}

function requireValue(argv, idx, flag) {
  if (idx >= argv.length || !argv[idx]) {
    throw new Error(`Missing value for ${flag}`);
  }
  return argv[idx];
}

/**
 * Extract the markdown body of `## [<version>]` from CHANGELOG.md.
 * Falls back to `Clipper v<version>` when missing or empty.
 * @param {string | null | undefined} changelogText
 * @param {string} version
 */
export function extractChangelogNotes(changelogText, version) {
  const fallback = `Clipper v${version}`;
  if (!changelogText) {
    return fallback;
  }

  const lines = changelogText.split(/\r?\n/);
  const targetPrefix = `## [${version}]`;
  let collecting = false;
  const collected = [];

  for (const line of lines) {
    if (!collecting) {
      if (
        line === targetPrefix ||
        (line.startsWith(targetPrefix) && /^\s/.test(line.slice(targetPrefix.length)))
      ) {
        collecting = true;
      }
      continue;
    }

    if (line.startsWith('## [')) {
      break;
    }
    collected.push(line);
  }

  const body = collected.join('\n').trim();
  return body || fallback;
}

/**
 * Read changelog text from disk if present; return null if missing.
 * @param {string} changelogPath
 */
function readChangelogIfExists(changelogPath) {
  try {
    return fs.readFileSync(changelogPath, 'utf8');
  } catch (err) {
    if (err && err.code === 'ENOENT') {
      return null;
    }
    throw err;
  }
}

/**
 * Find a release (draft or published) matching `tag` via GitHub CLI.
 * @param {string} repo
 * @param {string} tag
 */
function fetchReleaseByTag(repo, tag) {
  for (let page = 1; page <= 20; page += 1) {
    const raw = execFileSync(
      'gh',
      ['api', `repos/${repo}/releases?per_page=100&page=${page}`],
      { encoding: 'utf8' },
    );
    const releases = JSON.parse(raw);
    if (!Array.isArray(releases)) {
      throw new Error(`Unexpected response from gh api repos/${repo}/releases`);
    }
    const match = releases.find((r) => r && r.tag_name === tag);
    if (match) {
      return match;
    }
    if (releases.length < 100) {
      break;
    }
  }
  throw new Error(`Release not found for tag '${tag}' in '${repo}'`);
}

/**
 * Download an asset's raw content via GitHub API (works for draft and published releases).
 * @param {string} repo
 * @param {{ id: number, name: string }} asset
 */
function downloadReleaseAssetText(repo, asset) {
  return execFileSync(
    'gh',
    ['api', '-H', 'Accept: application/octet-stream', `repos/${repo}/releases/assets/${asset.id}`],
    { encoding: 'utf8' },
  );
}

/**
 * Build a Tauri v2 + Android updater manifest from release metadata and assets.
 * @param {{
 *   tag: string,
 *   repo: string,
 *   release: { published_at?: string | null, created_at?: string | null, assets?: Array<{ id: number, name: string }> },
 *   changelogText: string | null,
 *   fetchAssetText: (asset: { id: number, name: string }) => string,
 *   warn?: (msg: string) => void,
 * }} params
 */
export function buildManifest({
  tag,
  repo,
  release,
  changelogText,
  fetchAssetText,
  warn = (msg) => console.warn(msg),
}) {
  if (!tag) {
    throw new Error('Tag must be non-empty');
  }

  const version = tag.replace(/^v/, '');
  const notes = extractChangelogNotes(changelogText, version);
  const rawDate = release.published_at || release.created_at || new Date().toISOString();
  const pubDate = new Date(rawDate).toISOString();

  const assets = Array.isArray(release.assets) ? release.assets : [];
  const assetByName = new Map(assets.map((asset) => [asset.name, asset]));
  const canonicalUrl = (name) => `https://github.com/${repo}/releases/download/${tag}/${name}`;

  const desktopSpecs = [
    {
      assetName: `Clipper_${version}_aarch64.app.tar.gz`,
      keys: ['darwin-aarch64'],
    },
    {
      assetName: `Clipper_${version}_x64.app.tar.gz`,
      keys: ['darwin-x86_64'],
    },
    {
      assetName: `Clipper_${version}_x64-setup.exe`,
      keys: ['windows-x86_64', 'windows-x86_64-nsis'],
    },
    {
      assetName: `Clipper_${version}_x64_en-US.msi`,
      keys: ['windows-x86_64-msi'],
    },
  ];

  const platforms = {};
  for (const spec of desktopSpecs) {
    const asset = assetByName.get(spec.assetName);
    const sigAsset = assetByName.get(`${spec.assetName}.sig`);
    if (asset && sigAsset) {
      const signature = fetchAssetText(sigAsset).trim();
      if (!signature) {
        throw new Error(`Signature asset '${sigAsset.name}' is empty`);
      }
      const url = canonicalUrl(asset.name);
      for (const key of spec.keys) {
        platforms[key] = { signature, url };
      }
    } else if (asset && !sigAsset) {
      warn(`Warning: found '${asset.name}' without '${spec.assetName}.sig'; skipping ${spec.keys.join(', ')}`);
    }
  }

  const android = {};
  const apkName = `Clipper_${version}_android-arm64.apk`;
  const shaName = `${apkName}.sha256`;
  const apkAsset = assetByName.get(apkName);
  const shaAsset = assetByName.get(shaName);
  if (apkAsset && shaAsset) {
    const sha256 = fetchAssetText(shaAsset).trim().toLowerCase();
    if (!/^[0-9a-f]{64}$/.test(sha256)) {
      throw new Error(`Invalid sha256 in '${shaAsset.name}': '${sha256}'`);
    }
    android['arm64-v8a'] = {
      url: canonicalUrl(apkAsset.name),
      sha256,
    };
  } else if (apkAsset && !shaAsset) {
    warn(`Warning: found '${apkAsset.name}' without '${shaName}'; skipping android.arm64-v8a`);
  }

  if (Object.keys(platforms).length === 0 && Object.keys(android).length === 0) {
    throw new Error(
      `No updater-compatible platforms or Android assets found in release '${tag}' (${repo})`,
    );
  }

  const manifest = {
    version,
    notes,
    pub_date: pubDate,
    platforms,
  };
  if (Object.keys(android).length > 0) {
    manifest.android = android;
  }
  return manifest;
}

/**
 * Offline unit tests for changelog extraction and updater manifest assembly.
 */
function runSelfTest() {
  const sampleChangelog = [
    '# Changelog',
    '',
    '## [0.9.2]',
    '',
    '### Added',
    '- In-app updater support.',
    '',
    '## [0.9.1] - 2026-12-01',
    '',
    '- Image thumbnails.\r',
    '- Lightbox preview.',
    '',
  ].join('\n');

  assert.equal(
    extractChangelogNotes(sampleChangelog, '0.9.2'),
    '### Added\n- In-app updater support.',
  );
  assert.equal(
    extractChangelogNotes(sampleChangelog, '0.9.1'),
    '- Image thumbnails.\n- Lightbox preview.',
  );
  assert.equal(extractChangelogNotes(sampleChangelog, '0.9.0'), 'Clipper v0.9.0');
  assert.equal(extractChangelogNotes(null, '0.9.2'), 'Clipper v0.9.2');

  const version = '0.9.2';
  const tag = `v${version}`;
  const repo = 'mitiok2002/clipper';
  const shaHex = 'A'.repeat(64);

  const mockAssets = [
    { id: 1, name: `Clipper_${version}_aarch64.app.tar.gz` },
    { id: 2, name: `Clipper_${version}_aarch64.app.tar.gz.sig` },
    { id: 3, name: `Clipper_${version}_x64.app.tar.gz` },
    { id: 4, name: `Clipper_${version}_x64.app.tar.gz.sig` },
    { id: 5, name: `Clipper_${version}_x64-setup.exe` },
    { id: 6, name: `Clipper_${version}_x64-setup.exe.sig` },
    { id: 7, name: `Clipper_${version}_x64_en-US.msi` },
    { id: 8, name: `Clipper_${version}_x64_en-US.msi.sig` },
    { id: 9, name: `Clipper_${version}_android-arm64.apk` },
    { id: 10, name: `Clipper_${version}_android-arm64.apk.sha256` },
  ];

  const mockPayloads = {
    2: 'sig-darwin-arm64\n',
    4: 'sig-darwin-x64\n',
    6: 'sig-win-nsis\n',
    8: 'sig-win-msi\n',
    10: `${shaHex}\n`,
  };

  const manifest = buildManifest({
    tag,
    repo,
    release: {
      published_at: null,
      created_at: '2026-12-11T06:39:03Z',
      assets: mockAssets,
    },
    changelogText: sampleChangelog,
    fetchAssetText: (asset) => mockPayloads[asset.id],
  });

  assert.equal(manifest.version, version);
  assert.equal(manifest.notes, '### Added\n- In-app updater support.');
  assert.equal(manifest.pub_date, '2026-12-11T06:39:03.000Z');
  assert.deepEqual(manifest.platforms, {
    'darwin-aarch64': {
      signature: 'sig-darwin-arm64',
      url: `https://github.com/${repo}/releases/download/${tag}/Clipper_${version}_aarch64.app.tar.gz`,
    },
    'darwin-x86_64': {
      signature: 'sig-darwin-x64',
      url: `https://github.com/${repo}/releases/download/${tag}/Clipper_${version}_x64.app.tar.gz`,
    },
    'windows-x86_64': {
      signature: 'sig-win-nsis',
      url: `https://github.com/${repo}/releases/download/${tag}/Clipper_${version}_x64-setup.exe`,
    },
    'windows-x86_64-nsis': {
      signature: 'sig-win-nsis',
      url: `https://github.com/${repo}/releases/download/${tag}/Clipper_${version}_x64-setup.exe`,
    },
    'windows-x86_64-msi': {
      signature: 'sig-win-msi',
      url: `https://github.com/${repo}/releases/download/${tag}/Clipper_${version}_x64_en-US.msi`,
    },
  });
  assert.deepEqual(manifest.android, {
    'arm64-v8a': {
      url: `https://github.com/${repo}/releases/download/${tag}/Clipper_${version}_android-arm64.apk`,
      sha256: 'a'.repeat(64),
    },
  });

  const desktopOnly = buildManifest({
    tag,
    repo,
    release: {
      published_at: '2026-12-11T07:00:00Z',
      assets: mockAssets.slice(0, 2),
    },
    changelogText: null,
    fetchAssetText: (asset) => mockPayloads[asset.id],
  });
  assert.equal('android' in desktopOnly, false);
  assert.equal(desktopOnly.notes, `Clipper v${version}`);

  assert.throws(
    () =>
      buildManifest({
        tag,
        repo,
        release: { assets: [] },
        changelogText: null,
        fetchAssetText: () => '',
      }),
    /No updater-compatible platforms or Android assets found/,
  );

  assert.throws(
    () =>
      buildManifest({
        tag,
        repo,
        release: { assets: mockAssets.slice(8, 10) },
        changelogText: null,
        fetchAssetText: () => 'not-a-sha256',
      }),
    /Invalid sha256/,
  );

  console.log('generate-latest-json.mjs self-test passed');
}

function printHelp() {
  console.log(`Usage: generate-latest-json.mjs --tag <vX.Y.Z> [options]

Options:
  --tag <vX.Y.Z>       Release tag (required unless --self-test)
  --repo <owner/repo>  GitHub repository (default: ${DEFAULT_REPO})
  --changelog <path>   Path to CHANGELOG.md (default: ${DEFAULT_CHANGELOG})
  --out <path>         Output JSON path (default: ${DEFAULT_OUT})
  --upload             Upload <out> to <tag> via gh release upload --clobber
  --self-test          Run offline unit tests and exit 0
  -h, --help           Show this help message`);
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    return;
  }
  if (opts.selfTest) {
    runSelfTest();
    return;
  }
  if (!opts.tag) {
    throw new Error('--tag <vX.Y.Z> is required unless --self-test is set');
  }

  const release = fetchReleaseByTag(opts.repo, opts.tag);
  const changelogText = readChangelogIfExists(opts.changelog);
  const manifest = buildManifest({
    tag: opts.tag,
    repo: opts.repo,
    release,
    changelogText,
    fetchAssetText: (asset) => downloadReleaseAssetText(opts.repo, asset),
  });

  const outPath = path.resolve(opts.out);
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, `${JSON.stringify(manifest, null, 2)}\n`, 'utf8');
  console.log(`Wrote ${outPath} for ${opts.tag}`);

  if (opts.upload) {
    execFileSync('gh', ['release', 'upload', opts.tag, outPath, '--repo', opts.repo, '--clobber'], {
      stdio: 'inherit',
    });
  }
}

const isEntrypoint =
  process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url);

if (isEntrypoint) {
  try {
    main();
  } catch (err) {
    console.error(err instanceof Error ? err.message : String(err));
    process.exit(1);
  }
}
