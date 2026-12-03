import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

function run(cmd, args, opts = {}) {
  execFileSync(cmd, args, { stdio: "inherit", ...opts });
}

// 1. Validate zero personal identifiers in wrangler.jsonc
const wranglerRaw = readFileSync(resolve("wrangler.jsonc"), "utf8");
for (const forbidden of [
  /"account_id"\s*:/i,
  /"zone_id"\s*:/i,
  /"routes"\s*:/i,
  /\.cloudflareaccess\.com/i,
]) {
  if (forbidden.test(wranglerRaw)) {
    throw new Error(`[web/app] wrangler.jsonc violates zero-personal-config policy (${forbidden})`);
  }
}

// 2. Build self-contained SPA static bundle into dist/
run(process.execPath, [resolve("scripts/build.mjs")]);

// 3. Strict TypeScript check across BOTH Worker src/ (tsconfig.json) and src/+tests/ (tsconfig.check.json)
const tscBin = resolve("node_modules/.bin/tsc");
const isCi = process.env.CI === "true" || process.env.CI === "1";
if (existsSync(tscBin)) {
  console.log("[web/app] running tsc --noEmit (src/ worker runtime)...");
  run(tscBin, ["--noEmit"]);
  console.log("[web/app] running tsc --noEmit -p tsconfig.check.json (src/ + tests/)...");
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

// 4. Full automated test suite (auto-discovers all tests/*.test.ts including Golden Contracts!)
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
