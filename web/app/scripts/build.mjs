import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, extname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const appDir = resolve(__dirname, "..");
const publicDir = resolve(appDir, "public");
const sharedDir = resolve(appDir, "../shared");
const distDir = resolve(appDir, "dist");

if (!existsSync(publicDir)) {
  throw new Error("[web/app] missing public/ directory for SPA static assets");
}

const SHARED_FILES = ["tokens.css", "favicon.svg", "theme.js", "genui-policy.js"];
for (const file of SHARED_FILES) {
  if (!existsSync(resolve(sharedDir, file))) {
    throw new Error(`[web/app] missing shared asset: web/shared/${file}`);
  }
}

rmSync(distDir, { recursive: true, force: true });
mkdirSync(distDir, { recursive: true });
cpSync(publicDir, distDir, { recursive: true });
for (const file of SHARED_FILES) {
  cpSync(resolve(sharedDir, file), resolve(distDir, file));
}

function collectFiles(dir) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectFiles(full));
    } else {
      out.push(full);
    }
  }
  return out;
}

const EXTERNAL_ASSET_RE =
  /(?:<script[^>]+src\s*=\s*["']https?:\/\/|<link[^>]+href\s*=\s*["']https?:\/\/|@import\s+(?:url\()?["']?https?:\/\/|url\(\s*["']?https?:\/\/|https?:\/\/(?:cdn\.|unpkg\.com|cdnjs\.|fonts\.googleapis\.com|esm\.sh))/i;
const XSS_SINK_RE = /\b(?:innerHTML|outerHTML|insertAdjacentHTML|document\.write)\b/;
const UNSAFE_SANDBOX_RE =
  /(?:setAttribute\(\s*["']sandbox["']\s*,\s*["'][^"']*(?:allow-same-origin|allow-top-navigation|allow-popups)|sandbox\s*=\s*["'][^"']*(?:allow-same-origin|allow-top-navigation|allow-popups)|sandbox\.add\(\s*["'](?:allow-same-origin|allow-top-navigation|allow-popups)["']|TIER2_IFRAME_SANDBOX\s*=\s*["'][^"']*(?:allow-same-origin|allow-top-navigation|allow-popups))/i;

const builtFiles = collectFiles(distDir);
for (const full of builtFiles) {
  const ext = extname(full).toLowerCase();
  const rel = relative(distDir, full);
  if (![".html", ".js", ".css"].includes(ext)) continue;
  const content = readFileSync(full, "utf8");

  if (EXTERNAL_ASSET_RE.test(content)) {
    throw new Error(`[web/app] forbidden external CDN/asset reference detected in dist/${rel}`);
  }
  if (ext === ".js" && XSS_SINK_RE.test(content)) {
    throw new Error(`[web/app] forbidden DOM XSS sink detected in dist/${rel}`);
  }
  if (UNSAFE_SANDBOX_RE.test(content)) {
    throw new Error(`[web/app] Tier 2 iframe sandbox MUST NOT grant forbidden flags in dist/${rel}`);
  }
  if (rel === "index.html" && /\s(?:style|on[a-z]+)\s*=/i.test(content)) {
    throw new Error("[web/app] dist/index.html MUST NOT contain inline style= or on*= attributes (CSP)");
  }
}

console.log(`[web/app] built ${builtFiles.length} self-contained SPA assets into dist/`);
