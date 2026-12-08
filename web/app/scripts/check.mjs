import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { resolve } from "node:path";

function run(cmd, args, opts = {}) {
  execFileSync(cmd, args, { stdio: "inherit", ...opts });
}

run(process.execPath, [resolve("scripts/build.mjs")]);

const tscBin = resolve("node_modules/.bin/tsc");
const isCi = process.env.CI === "true" || process.env.CI === "1";
if (existsSync(tscBin)) {
  console.log("[web/app] running tsc --noEmit (src/shared contracts)...");
  run(tscBin, ["--noEmit"]);
  console.log("[web/app] running tsc --noEmit -p tsconfig.check.json (src/shared + tests/)...");
  run(tscBin, ["--noEmit", "-p", resolve("tsconfig.check.json")]);
} else if (isCi) {
  throw new Error(
    "[web/app] CI=true requires TypeScript (node_modules/.bin/tsc missing). Run `npm install` before `npm run check`.",
  );
} else {
  console.warn(
    "[web/app] WARNING: local tsc not installed; skipping typecheck locally (CI=true will fail hard)",
  );
}

const testsDir = resolve("tests");
const testFiles = readdirSync(testsDir)
  .filter((name) => name.endsWith(".test.ts"))
  .sort()
  .map((name) => resolve(testsDir, name));

if (testFiles.length === 0) {
  throw new Error("[web/app] no *.test.ts files found in tests/");
}

console.log(`[web/app] running automated test suite (${testFiles.length} test files)...`);
run(process.execPath, ["--no-warnings=ExperimentalWarning", "--test", ...testFiles]);

console.log("[web/app] all checks passed");
