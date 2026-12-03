import { cpSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const publicDir = resolve("public");
const distDir = resolve("dist");

if (!existsSync(publicDir)) {
  throw new Error("[web/app] missing public/ directory for SPA static assets");
}

// Verify zero external CDN links in self-contained SPA assets
for (const filename of ["index.html", "styles.css", "app.js", "genui.js"]) {
  const full = resolve(publicDir, filename);
  const content = readFileSync(full, "utf8");
  if (/https?:\/\/(?:cdn\.|unpkg\.com|cdnjs\.|fonts\.googleapis\.com|esm\.sh)/i.test(content)) {
    throw new Error(`[web/app] forbidden external CDN reference detected in public/${filename}`);
  }
}

// Verify Tier 2 sandbox never uses allow-same-origin in client renderer
const genuiSrc = readFileSync(resolve(publicDir, "genui.js"), "utf8");
if (genuiSrc.includes('setAttribute("sandbox", "allow-scripts allow-same-origin') ||
    genuiSrc.includes("TIER2_SANDBOX_ATTR = \"allow-scripts allow-same-origin")) {
  throw new Error("[web/app] Tier 2 iframe sandbox MUST NOT include allow-same-origin");
}

rmSync(distDir, { recursive: true, force: true });
mkdirSync(distDir, { recursive: true });
cpSync(publicDir, distDir, { recursive: true });
console.log("[web/app] built self-contained SPA assets into dist/");
