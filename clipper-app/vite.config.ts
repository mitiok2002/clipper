import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { transform as lightningTransform } from 'lightningcss';
import postcss from 'postcss';
import { defineConfig, type Plugin } from 'vite';

const __dirname = fileURLToPath(new URL('.', import.meta.url));

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

function hasTopLevelWhitespace(value: string): boolean {
  let depth = 0;
  for (let i = 0; i < value.length; i++) {
    const ch = value[i];
    if (ch === '(') depth++;
    else if (ch === ')') depth = Math.max(0, depth - 1);
    else if (depth === 0 && /\s/.test(ch)) return true;
  }
  return false;
}

function unwrapWhereSelectors(selector: string): string {
  let sel = selector;
  sel = sel.replace(/\[hidden\]:where\(:not\(\[hidden=until-found\]\)\)/g, '[hidden]');
  sel = sel.replace(
    /input:where\(\[type=button\],\[type=reset\],\[type=submit\]\)/g,
    'input[type=button],input[type=reset],input[type=submit]',
  );
  sel = sel.replace(/abbr:where\(\[title\]\)/g, 'abbr[title]');
  sel = sel.replace(
    /:where\(select:is\(\[multiple\],\[size\]\)\)\s+optgroup\s+option/g,
    'select[multiple] optgroup option,select[size] optgroup option',
  );
  sel = sel.replace(
    /:where\(select:is\(\[multiple\],\[size\]\)\)\s+optgroup/g,
    'select[multiple] optgroup,select[size] optgroup',
  );
  while (/:where\(/.test(sel)) {
    const next = sel.replace(/:where\(([^()]+(?:\([^()]*\)[^()]*)*)\)/g, '$1');
    if (next === sel) break;
    sel = next;
  }
  return sel;
}

function transformLegacyCss(source: string): string {
  const root = postcss.parse(source);

  // 1. Unwrap all @layer blocks (including nested ones) so Chrome 80/83 parses all rules
  let unwrapped = true;
  while (unwrapped) {
    unwrapped = false;
    root.walkAtRules('layer', (atRule) => {
      if (atRule.nodes && atRule.nodes.length > 0) {
        atRule.replaceWith(atRule.nodes);
      } else {
        atRule.remove();
      }
      unwrapped = true;
    });
  }

  // 2. Remove @property, unwrap @property fallback @supports, drop @supports(color:color-mix(...))
  root.walkAtRules((atRule) => {
    if (atRule.name === 'property') {
      atRule.remove();
    } else if (atRule.name === 'supports') {
      if (atRule.params.includes('-webkit-hyphens:none')) {
        if (atRule.nodes && atRule.nodes.length > 0) {
          atRule.replaceWith(atRule.nodes);
        } else {
          atRule.remove();
        }
      } else if (atRule.params.includes('color-mix')) {
        atRule.remove();
      }
    }
  });

  // 3. Rewrite :where() / :is() selectors to Chrome 80/83 compatible selectors
  root.walkRules((rule) => {
    if (rule.selector.includes(':where') || rule.selector.includes(':is')) {
      rule.selector = unwrapWhereSelectors(rule.selector);
    }
  });

  // 4. Expand single-value logical shorthands (Chrome < 87) when calc(var(--spacing) * ...) prevents lightningcss expansion
  root.walkDecls((decl) => {
    const val = decl.value.trim();
    if (hasTopLevelWhitespace(val)) return;

    if (decl.prop === 'inset') {
      decl.replaceWith([
        decl.clone({ prop: 'top', value: val }),
        decl.clone({ prop: 'right', value: val }),
        decl.clone({ prop: 'bottom', value: val }),
        decl.clone({ prop: 'left', value: val }),
      ]);
    } else if (decl.prop === 'padding-inline') {
      decl.replaceWith([
        decl.clone({ prop: 'padding-left', value: val }),
        decl.clone({ prop: 'padding-right', value: val }),
      ]);
    } else if (decl.prop === 'padding-block') {
      decl.replaceWith([
        decl.clone({ prop: 'padding-top', value: val }),
        decl.clone({ prop: 'padding-bottom', value: val }),
      ]);
    } else if (decl.prop === 'margin-inline') {
      decl.replaceWith([
        decl.clone({ prop: 'margin-left', value: val }),
        decl.clone({ prop: 'margin-right', value: val }),
      ]);
    } else if (decl.prop === 'margin-block') {
      decl.replaceWith([
        decl.clone({ prop: 'margin-top', value: val }),
        decl.clone({ prop: 'margin-bottom', value: val }),
      ]);
    }
  });

  // 5. Downlevel oklch()/oklab(), CSS nesting, and modern syntax for Chrome 80+
  const transformed = lightningTransform({
    filename: 'main-legacy.css',
    code: Buffer.from(root.toString()),
    targets: { chrome: 80 << 16 },
    minify: true,
  });

  // 6. Flexbox gap fallback for Chrome < 88 (aspect-ratio shipped in Chrome 88; flex gap in Chrome 84)
  const gapSizes: Array<[string, string]> = [
    ['1', '0.25rem'],
    ['1\\.5', '0.375rem'],
    ['2', '0.5rem'],
    ['2\\.5', '0.625rem'],
    ['3', '0.75rem'],
    ['4', '1rem'],
  ];
  const gapRules = gapSizes
    .map(
      ([cls, size]) =>
        `.flex.gap-${cls}>*+*,.inline-flex.gap-${cls}>*+*{margin-left:${size}}.flex-col.gap-${cls}>*+*{margin-left:0;margin-top:${size}}`,
    )
    .join('');

  return `${transformed.code.toString()}@supports not (aspect-ratio: 1){${gapRules}}`;
}

function legacyWebViewCssPlugin(): Plugin {
  return {
    name: 'legacy-webview-css',
    apply: 'build',
    generateBundle(_options, bundle) {
      const mainCss = Object.values(bundle).find(
        (item) =>
          item.type === 'asset' &&
          item.fileName.startsWith('assets/main-') &&
          item.fileName.endsWith('.css'),
      );
      if (!mainCss || mainCss.type !== 'asset') return;

      const source =
        typeof mainCss.source === 'string' ? mainCss.source : Buffer.from(mainCss.source).toString('utf8');

      this.emitFile({
        type: 'asset',
        fileName: 'assets/main-legacy.css',
        source: transformLegacyCss(source),
      });
    },
  };
}

// https://vitejs.dev/config/
export default defineConfig(async () => ({
  plugins: [legacyWebViewCssPlugin()],
  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent vite from obscuring rust errors
  clearScreen: false,
  build: {
    rollupOptions: {
      input: {
        main: resolve(__dirname, 'index.html'),
        dropzone: resolve(__dirname, 'dropzone.html'),
      },
    },
  },
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: 'ws',
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell vite to ignore watching `src-tauri`
      ignored: ['**/src-tauri/**'],
    },
  },
}));
