import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "path";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { env } from "node:process";
import type { Plugin } from "vite";

const host = env.TAURI_DEV_HOST;
const sourceRoot = new URL("../", import.meta.url);

function readGit(...args: string[]): string {
  try {
    return execFileSync("git", args, {
      cwd: sourceRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
  } catch {
    return "";
  }
}

function buildGuideUrl(): string {
  const hasCheckout = existsSync(new URL(".git", sourceRoot));
  const ciRepository = env.GITHUB_ACTIONS === "true" ? env.GITHUB_REPOSITORY ?? "" : "";
  const isGitHubBuild = /^[a-z0-9-]+\/[a-z0-9_.-]+$/i.test(ciRepository);
  const origin = hasCheckout ? readGit("config", "--get", "remote.origin.url") : "";
  const localRepository = origin.match(
    /^(?:https:\/\/github\.com\/|ssh:\/\/git@github\.com\/|git@github\.com:)([a-z0-9-]+\/[a-z0-9_.-]+?)(?:\.git)?\/?$/i,
  )?.[1];
  const repository = isGitHubBuild ? ciRepository : localRepository ?? "nickxiaowei/MaaPetit";
  const publishedCheckout = hasCheckout && (isGitHubBuild || (
    localRepository && readGit("branch", "--remotes", "--contains", "HEAD", "--list", "origin/*")
  ));
  const revision = publishedCheckout ? readGit("rev-parse", "HEAD") : "";
  const ref = /^[a-f0-9]{40}$/i.test(revision) ? revision : "HEAD";
  return `https://github.com/${repository}/blob/${ref}/docs/zh-cn/develop/build.md`;
}

const pkg = JSON.parse(
  readFileSync(new URL("./package.json", import.meta.url), "utf-8")
) as { version?: string };
const mxuVersion = pkg.version ?? "0.0.0";

function aggregatorLocalIcons(): Plugin {
  const paths = JSON.parse(readFileSync(path.resolve(__dirname, 'src/data/aggregatorWikiIcons.json'), 'utf8')) as Record<string, string>;
  const directory = path.resolve(__dirname, '../cache/aggregator/icons');
  return { name: 'aggregator-local-icons', apply: 'serve', configureServer(server) {
    server.middlewares.use(async (request, response, next) => {
      const url = new URL(request.url ?? '/', 'http://localhost');
      if (url.pathname !== '/api/aggregator/icon') return next();
      const name = url.searchParams.get('name') ?? '', rel = Object.prototype.hasOwnProperty.call(paths, name) ? paths[name] : '';
      if (!name || /[\x00-\x1f\x7f/\\<>:"|?*]/.test(name) || name.includes('..') || /[. ]$/.test(name) || !/^[0-9a-f]\/[0-9a-f]{2}\/[A-Za-z0-9_-]+\.(?:png|webp|jpe?g)$/.test(rel)) {
        response.statusCode = 400; response.end('Invalid icon name'); return;
      }
      try {
        const extension = rel.split('.').pop()!, file = path.join(directory, `${name}.${extension}`);
        if ((await stat(file)).size > 2 * 1024 * 1024) return next();
        const bytes = await readFile(file);
        const mime = bytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])) ? 'image/png'
          : bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255 ? 'image/jpeg'
            : bytes.toString('ascii', 0, 4) === 'RIFF' && bytes.toString('ascii', 8, 12) === 'WEBP' ? 'image/webp' : '';
        if (!mime) return next();
        response.setHeader('Content-Type', mime); response.setHeader('Cache-Control', 'public, max-age=31536000, immutable');
        response.setHeader('X-Content-Type-Options', 'nosniff'); response.end(bytes);
      } catch { next(); }
    });
  } };
}

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [aggregatorLocalIcons(), react(), tailwindcss()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
      "@resource-data": path.resolve(__dirname, "../resource/data"),
    },
  },
  define: {
    __MAAPETIT_PROJECT_UPDATES_ENABLED__: false,
    __MXU_VERSION__: JSON.stringify(mxuVersion),
    __MAAPETIT_BUILD_GUIDE_URL__: JSON.stringify(buildGuideUrl()),
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          const normalizedId = id.replace(/\\/g, "/");
          if (normalizedId.includes("node_modules")) {
            // React 核心 - 必须精确匹配 react-dom
            if (normalizedId.includes("/react-dom/")) {
              return "vendor-react-dom";
            }
            if (normalizedId.includes("/react/")) {
              return "vendor-react";
            }
            // Markdown 渲染
            if (normalizedId.includes("/marked/") || normalizedId.includes("/dompurify/")) {
              return "vendor-markdown";
            }
            // 工具库
            if (
              normalizedId.includes("/semver/") ||
              normalizedId.includes("/jsonc-parser/") ||
              normalizedId.includes("/clsx/") ||
              normalizedId.includes("/loglevel/")
            ) {
              return "vendor-utils";
            }
            // 国际化（并入 React vendor，避免 chunk 环依赖）
            if (normalizedId.includes("/i18next/") || normalizedId.includes("/react-i18next/")) {
              return "vendor-react";
            }
            // UI 组件
            if (
              normalizedId.includes("/lucide-react/") ||
              normalizedId.includes("/react-colorful/") ||
              normalizedId.includes("/@radix-ui/")
            ) {
              return "vendor-ui";
            }
            // 拖拽
            if (normalizedId.includes("/@dnd-kit/")) {
              return "vendor-dnd";
            }
            // Tauri 相关
            if (normalizedId.includes("/@tauri-apps/")) {
              return "vendor-tauri";
            }
          }
        },
      },
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // Static build previews must not inherit the development backend proxies.
  preview: {
    proxy: {},
  },
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
    fs: {
      allow: [path.resolve(__dirname), path.resolve(__dirname, "../resource/data")],
    },
    // Browser development can fetch community data through the dev server.
    proxy: {
      "/xbgd-dev-api": {
        target: "https://xbgd.sanha2333.cn",
        changeOrigin: true,
        followRedirects: false,
        rewrite: (requestPath) => requestPath.replace(/^\/xbgd-dev-api/, "/api"),
      },
    },
  },
}));
