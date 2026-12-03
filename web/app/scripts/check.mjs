import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

function run(cmd, args, opts = {}) {
  execFileSync(cmd, args, { stdio: "inherit", ...opts });
}

// 1. Validate zero personal identifiers in wrangler.jsonc
const wranglerRaw = readFileSync(resolve("wrangler.jsonc"), "utf8");
for (const forbidden of [/"account_id"\s*:/i, /"zone_id"\s*:/i, /"routes"\s*:/i, /\.cloudflareaccess\.com/i]) {
  if (forbidden.test(wranglerRaw)) {
    throw new Error(`[web/app] wrangler.jsonc violates zero-personal-config policy (${forbidden})`);
  }
}

// 2. Build self-contained SPA static bundle into dist/
run(process.execPath, [resolve("scripts/build.mjs")]);

// 3. Strict TypeScript check when local devDependencies are installed
const tscBin = resolve("node_modules/.bin/tsc");
if (existsSync(tscBin)) {
  console.log("[web/app] running tsc --noEmit...");
  run(tscBin, ["--noEmit"]);
} else {
  console.log("[web/app] local tsc not installed; running Node 22 native TypeScript test suite");
}

// 4. Full automated test suite (runs natively on Node 22 with zero external deps!)
console.log("[web/app] running automated test suite...");
run(process.execPath, [
  "--no-warnings=ExperimentalWarning",
  "--test",
  resolve("tests/a2a-relay.test.ts"),
  resolve("tests/security.test.ts"),
  resolve("tests/genui-deploy.test.ts"),
]);

console.log("[web/app] all checks passed");
