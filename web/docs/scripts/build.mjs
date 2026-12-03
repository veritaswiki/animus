import { cpSync, mkdirSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const distDir = resolve("dist");
rmSync(distDir, { recursive: true, force: true });
mkdirSync(distDir, { recursive: true });
cpSync(resolve("public"), distDir, { recursive: true });
console.log("[web/docs] built static bundle into dist/");
