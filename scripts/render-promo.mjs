#!/usr/bin/env node

import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');

function parseArgs(argv) {
  const opts = {
    quick: false,
    fps: 30,
    outDir: path.join(REPO_ROOT, 'docs', 'assets'),
  };

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--quick') {
      opts.quick = true;
    } else if (arg === '--fps') {
      const val = Number(argv[++i]);
      if (!Number.isFinite(val) || val <= 0 || val > 120) {
        throw new Error(`Invalid --fps value: ${argv[i]}`);
      }
      opts.fps = val;
    } else if (arg === '--out-dir') {
      opts.outDir = path.resolve(argv[++i]);
    } else if (arg === '--help' || arg === '-h') {
      console.log('Usage: render-promo.mjs [--quick] [--fps <n>] [--out-dir <dir>]');
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return opts;
}

function findChromeBinary() {
  const candidates = [
    process.env.CHROME_BIN,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/Applications/Chromium.app/Contents/MacOS/Chromium',
    'google-chrome',
    'chromium',
    'chromium-browser',
  ].filter(Boolean);

  for (const candidate of candidates) {
    if (candidate.startsWith('/')) {
      if (fs.existsSync(candidate)) return candidate;
    } else {
      try {
        const resolved = execFileSync('which', [candidate], { encoding: 'utf8' }).trim();
        if (resolved) return resolved;
      } catch {
        // ignore missing binary
      }
    }
  }
  throw new Error('Could not find Chrome/Chromium binary. Set CHROME_BIN to override.');
}

function runFfmpeg(args) {
  execFileSync('ffmpeg', args, { stdio: ['ignore', 'pipe', 'pipe'] });
}

class CDPClient {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.nextId = 1;
    this.pending = new Map();
    this.listeners = new Map();
  }

  async connect() {
    await new Promise((resolve, reject) => {
      const onOpen = () => {
        cleanup();
        resolve();
      };
      const onError = (err) => {
        cleanup();
        reject(new Error(`WebSocket connection failed: ${err?.message || err}`));
      };
      const cleanup = () => {
        this.ws.removeEventListener('open', onOpen);
        this.ws.removeEventListener('error', onError);
      };
      this.ws.addEventListener('open', onOpen);
      this.ws.addEventListener('error', onError);
    });

    this.ws.addEventListener('message', (event) => {
      const msg = JSON.parse(typeof event.data === 'string' ? event.data : event.data.toString());
      if (msg.id !== undefined) {
        const entry = this.pending.get(msg.id);
        if (entry) {
          this.pending.delete(msg.id);
          if (msg.error) {
            entry.reject(new Error(`CDP ${entry.method}: ${msg.error.message}`));
          } else {
            entry.resolve(msg.result);
          }
        }
      } else if (msg.method) {
        const handlers = this.listeners.get(msg.method);
        if (handlers) {
          for (const h of handlers) h(msg.params || {});
        }
      }
    });
  }

  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject, method });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  once(method) {
    return new Promise((resolve) => {
      let set = this.listeners.get(method);
      if (!set) {
        set = new Set();
        this.listeners.set(method, set);
      }
      const wrapper = (params) => {
        set.delete(wrapper);
        resolve(params);
      };
      set.add(wrapper);
    });
  }

  async eval(expression) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`Page eval error: ${JSON.stringify(res.exceptionDetails)}`);
    }
    return res.result?.value;
  }

  async close() {
    if (this.ws.readyState === WebSocket.OPEN) {
      this.ws.close();
    }
  }
}

async function launchChrome(chromeBin, userDataDir) {
  const args = [
    '--headless=new',
    '--remote-debugging-port=0',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-gpu',
    '--allow-file-access-from-files',
    '--window-size=1280,720',
    `--user-data-dir=${userDataDir}`,
    'about:blank',
  ];

  const proc = spawn(chromeBin, args, { stdio: ['ignore', 'ignore', 'pipe'] });

  const wsBrowserUrl = await new Promise((resolve, reject) => {
    let stderr = '';
    const timer = setTimeout(() => {
      reject(new Error(`Timed out waiting for Chrome DevTools endpoint.\nStderr:\n${stderr}`));
    }, 15000);

    proc.stderr.on('data', (chunk) => {
      stderr += chunk.toString();
      const match = stderr.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (match) {
        clearTimeout(timer);
        resolve(match[1]);
      }
    });

    proc.on('exit', (code) => {
      clearTimeout(timer);
      reject(new Error(`Chrome exited early with code ${code}.\nStderr:\n${stderr}`));
    });
  });

  const parsed = new URL(wsBrowserUrl);
  const targetsRes = await fetch(`http://127.0.0.1:${parsed.port}/json/list`);
  if (!targetsRes.ok) {
    throw new Error(`Failed to fetch /json/list: ${targetsRes.status}`);
  }
  const targets = await targetsRes.json();
  const pageTarget = targets.find((t) => t.type === 'page') || targets[0];
  if (!pageTarget?.webSocketDebuggerUrl) {
    throw new Error(`No page target found in ${JSON.stringify(targets)}`);
  }

  return { proc, wsUrl: pageTarget.webSocketDebuggerUrl };
}

async function capturePng(cdp, outPath) {
  await cdp.eval('new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))');
  const { data } = await cdp.send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(outPath, Buffer.from(data, 'base64'));
}

function encodeGifWithLimit(framesPattern, fps, palettePath, outGifPath, maxBytes) {
  const attempts = [
    { scale: 880, gifFps: 15, colors: 128 },
    { scale: 800, gifFps: 15, colors: 112 },
    { scale: 760, gifFps: 12, colors: 96 },
    { scale: 680, gifFps: 12, colors: 80 },
  ];

  for (const cfg of attempts) {
    runFfmpeg([
      '-y',
      '-framerate',
      String(fps),
      '-i',
      framesPattern,
      '-vf',
      `fps=${cfg.gifFps},scale=${cfg.scale}:-1:flags=lanczos,palettegen=max_colors=${cfg.colors}:stats_mode=diff`,
      palettePath,
    ]);
    runFfmpeg([
      '-y',
      '-framerate',
      String(fps),
      '-i',
      framesPattern,
      '-i',
      palettePath,
      '-lavfi',
      `fps=${cfg.gifFps},scale=${cfg.scale}:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=3`,
      outGifPath,
    ]);
    const size = fs.statSync(outGifPath).size;
    console.log(
      `GIF attempt (scale=${cfg.scale}, fps=${cfg.gifFps}, colors=${cfg.colors}): ${(size / (1024 * 1024)).toFixed(2)} MB`,
    );
    if (size <= maxBytes) {
      return;
    }
  }
  throw new Error(`Could not compress demo.gif below ${(maxBytes / (1024 * 1024)).toFixed(2)} MB`);
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const stageHtmlPath = path.join(__dirname, 'promo-stage.html');
  const iconPngPath = path.join(REPO_ROOT, 'clipper-app', 'src-tauri', 'icons', 'icon.png');
  const readmeOutDir = path.join(opts.outDir, 'readme');
  const promoOutDir = path.join(opts.outDir, 'promo');

  fs.mkdirSync(readmeOutDir, { recursive: true });
  fs.mkdirSync(promoOutDir, { recursive: true });

  // 1. Render 192x192 logo.png via ffmpeg
  const logoPath = path.join(readmeOutDir, 'logo.png');
  runFfmpeg(['-y', '-i', iconPngPath, '-vf', 'scale=192:192:flags=lanczos', logoPath]);
  console.log(`Generated ${logoPath}`);

  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'clipper-promo-'));
  const chromeProfileDir = path.join(tmpRoot, 'chrome-profile');
  const framesDir = path.join(tmpRoot, 'frames');
  fs.mkdirSync(chromeProfileDir, { recursive: true });
  fs.mkdirSync(framesDir, { recursive: true });

  let chromeProc = null;
  let cdp = null;

  try {
    const chromeBin = findChromeBinary();
    const launched = await launchChrome(chromeBin, chromeProfileDir);
    chromeProc = launched.proc;
    cdp = new CDPClient(launched.wsUrl);
    await cdp.connect();

    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');

    const loadDone = cdp.once('Page.loadEventFired');
    await cdp.send('Page.navigate', { url: pathToFileURL(stageHtmlPath).href });
    await loadDone;

    // Inject icon.png as data URL and wait for fonts + images
    const iconDataUrl = `data:image/png;base64,${fs.readFileSync(iconPngPath).toString('base64')}`;
    const fontInfo = await cdp.eval(`(async () => {
      window.setIconDataUrl(${JSON.stringify(iconDataUrl)});
      await document.fonts.ready;
      await Promise.all([...document.images].map((img) => img.decode().catch(() => {})));
      return {
        fontsLoaded: [...document.fonts].filter((f) => f.status === 'loaded').length,
        fontsTotal: document.fonts.size
      };
    })()`);
    console.log(`Fonts ready: ${fontInfo.fontsLoaded}/${fontInfo.fontsTotal} loaded`);

    // 2. Render 3 static README panels at 960x624
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: 960,
      height: 624,
      deviceScaleFactor: 1,
      mobile: false,
    });

    for (const card of ['sync', 'menubar', 'security']) {
      await cdp.eval(`window.renderStaticCard(${JSON.stringify(card)})`);
      const outPath = path.join(readmeOutDir, `panel-${card}.png`);
      await capturePng(cdp, outPath);
      console.log(`Generated ${outPath}`);
    }

    if (!opts.quick) {
      // 3. Render full 24s animation frames at 1280x720
      await cdp.send('Emulation.setDeviceMetricsOverride', {
        width: 1280,
        height: 720,
        deviceScaleFactor: 1,
        mobile: false,
      });

      const durationSec = 24;
      const totalFrames = Math.round(durationSec * opts.fps);
      console.log(`Rendering ${totalFrames} frames at ${opts.fps} fps...`);

      for (let i = 0; i < totalFrames; i++) {
        const t = i / opts.fps;
        await cdp.eval(`window.renderAt(${t.toFixed(5)})`);
        const framePath = path.join(framesDir, `frame_${String(i).padStart(4, '0')}.png`);
        await capturePng(cdp, framePath);
        if ((i + 1) % 120 === 0 || i + 1 === totalFrames) {
          console.log(`  Captured ${i + 1}/${totalFrames} frames`);
        }
      }

      const framesPattern = path.join(framesDir, 'frame_%04d.png');
      const mp4Path = path.join(promoOutDir, 'clipper-demo.mp4');
      runFfmpeg([
        '-y',
        '-framerate',
        String(opts.fps),
        '-i',
        framesPattern,
        '-c:v',
        'libx264',
        '-pix_fmt',
        'yuv420p',
        '-crf',
        '21',
        '-movflags',
        '+faststart',
        mp4Path,
      ]);
      console.log(`Generated ${mp4Path}`);

      const gifPath = path.join(readmeOutDir, 'demo.gif');
      const palettePath = path.join(tmpRoot, 'palette.png');
      const maxGifBytes = 4.5 * 1024 * 1024;
      encodeGifWithLimit(framesPattern, opts.fps, palettePath, gifPath, maxGifBytes);
      console.log(`Generated ${gifPath}`);
    }
  } finally {
    if (cdp) {
      try {
        await cdp.close();
      } catch {
        // ignore
      }
    }
    if (chromeProc && chromeProc.exitCode === null) {
      await new Promise((resolve) => {
        const timer = setTimeout(resolve, 2000);
        chromeProc.once('exit', () => {
          clearTimeout(timer);
          resolve();
        });
        chromeProc.kill('SIGKILL');
      });
    }
    fs.rmSync(tmpRoot, { recursive: true, force: true, maxRetries: 6, retryDelay: 100 });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
