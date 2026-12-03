import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { PAGES, renderLayout } from "../src/pages.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const docsDir = resolve(__dirname, "..");
const distDir = resolve(docsDir, "dist");
const publicDir = resolve(docsDir, "public");
const sharedDir = resolve(docsDir, "../shared");

const SHARED_ASSETS = ["tokens.css", "favicon.svg", "theme.js"];
for (const file of SHARED_ASSETS) {
  if (!existsSync(resolve(sharedDir, file))) {
    throw new Error(`[web/docs] missing shared asset: web/shared/${file}`);
  }
}

rmSync(distDir, { recursive: true, force: true });
mkdirSync(resolve(distDir, "assets"), { recursive: true });
cpSync(publicDir, distDir, { recursive: true });
for (const file of SHARED_ASSETS) {
  cpSync(resolve(sharedDir, file), resolve(distDir, "assets", file));
}

for (const page of PAGES) {
  const html = renderLayout(page);
  const outFile = resolve(distDir, page.outPath);
  mkdirSync(dirname(outFile), { recursive: true });
  writeFileSync(outFile, html, "utf8");
}

console.log(`[web/docs] built ${PAGES.length} static pages + shared assets into dist/`);
