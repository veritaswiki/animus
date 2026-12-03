import { cpSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { PAGES, renderLayout } from "../src/pages.mjs";

const distDir = resolve("dist");
const publicDir = resolve("public");

rmSync(distDir, { recursive: true, force: true });
mkdirSync(distDir, { recursive: true });
cpSync(publicDir, distDir, { recursive: true });

for (const page of PAGES) {
  const html = renderLayout(page);
  const outFile = resolve(distDir, page.outPath);
  mkdirSync(dirname(outFile), { recursive: true });
  writeFileSync(outFile, html, "utf8");
}

console.log(`[web/docs] built ${PAGES.length} static pages into dist/`);
