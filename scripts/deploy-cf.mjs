#!/usr/bin/env node
/**
 * Zero-Pollution Cloudflare Workers Deployment Orchestrator for Animus (`animus.wiki` & `app.animus.wiki`).
 *
 * Reads generic base `wrangler.jsonc` templates, merges environment/CLI custom domains and
 * non-secret runtime vars into a transient gitignored `.wrangler.deploy.jsonc`, runs
 * `wrangler deploy` (or offline `--dry-run`), and unconditionally deletes the temp file.
 *
 * NEVER writes secrets, account_id, zone_id, or API tokens into repository files.
 */

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(__dirname, "..");

const HOSTNAME_RE = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$/i;

/**
 * Strips `//` and `/* *\/` comments from JSONC while preserving string literals (including `https://`).
 */
export function stripJsoncComments(source) {
  let out = "";
  let inString = false;
  let escapeNext = false;
  let i = 0;

  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];

    if (inString) {
      out += ch;
      if (escapeNext) {
        escapeNext = false;
      } else if (ch === "\\") {
        escapeNext = true;
      } else if (ch === '"') {
        inString = false;
      }
      i++;
      continue;
    }

    if (ch === '"') {
      inString = true;
      out += ch;
      i++;
      continue;
    }

    if (ch === "/" && next === "/") {
      i += 2;
      while (i < source.length && source[i] !== "\n") i++;
      continue;
    }

    if (ch === "/" && next === "*") {
      i += 2;
      while (i < source.length && !(source[i] === "*" && source[i + 1] === "/")) i++;
      i += 2;
      continue;
    }

    out += ch;
    i++;
  }

  return out;
}

export function parseJsonc(raw) {
  return JSON.parse(stripJsoncComments(raw));
}

export function parseCliArgs(argv, env = process.env) {
  const opts = {
    target: "all",
    dryRun: false,
    docsDomain: (env.ANIMUS_DOCS_DOMAIN || "").trim(),
    appDomain: (env.ANIMUS_APP_DOMAIN || "").trim(),
    r2Bucket: (env.ANIMUS_R2_BUCKET || "").trim(),
    skipBuild: false,
    skipSmoke: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--target") {
      opts.target = argv[++i] || "";
    } else if (arg.startsWith("--target=")) {
      opts.target = arg.slice("--target=".length);
    } else if (arg === "--dry-run") {
      opts.dryRun = true;
    } else if (arg === "--docs-domain") {
      opts.docsDomain = (argv[++i] || "").trim();
    } else if (arg === "--app-domain") {
      opts.appDomain = (argv[++i] || "").trim();
    } else if (arg === "--r2-bucket") {
      opts.r2Bucket = (argv[++i] || "").trim();
    } else if (arg === "--skip-build") {
      opts.skipBuild = true;
    } else if (arg === "--skip-smoke") {
      opts.skipSmoke = true;
    } else if (arg === "-h" || arg === "--help") {
      opts.help = true;
    } else {
      throw new Error(`Unknown CLI argument: ${arg}`);
    }
  }

  if (!["docs", "app", "all"].includes(opts.target)) {
    throw new Error(`Invalid --target '${opts.target}'. Expected one of: docs | app | all`);
  }
  return opts;
}

/**
 * Validates that base config is strictly generic and merges ephemeral deployment overrides.
 */
export function buildDeployConfig({ target, baseConfig, domain = "", r2Bucket = "", env = process.env }) {
  if ("account_id" in baseConfig || "zone_id" in baseConfig || "routes" in baseConfig) {
    throw new Error(
      `Base wrangler.jsonc for '${target}' MUST NOT contain hardcoded account_id, zone_id, or routes`,
    );
  }

  const merged = structuredClone(baseConfig);

  if (domain) {
    if (!HOSTNAME_RE.test(domain)) {
      throw new Error(`Invalid custom domain hostname '${domain}' for target '${target}'`);
    }
    merged.routes = [{ pattern: domain, custom_domain: true }];
  }

  if (target === "app") {
    const vars = { ...(merged.vars || {}) };
    const teamDomain = (env.CF_ACCESS_TEAM_DOMAIN || "").trim();
    const accessAud = (env.CF_ACCESS_AUD || "").trim();
    const hubSigningKeyId = (env.ANIMUS_HUB_SIGNING_KEY_ID || "").trim();
    if (teamDomain) vars.CF_ACCESS_TEAM_DOMAIN = teamDomain;
    if (accessAud) vars.CF_ACCESS_AUD = accessAud;
    if (hubSigningKeyId) vars.ANIMUS_HUB_SIGNING_KEY_ID = hubSigningKeyId;
    merged.vars = vars;

    if (r2Bucket) {
      merged.r2_buckets = [{ binding: "ARTIFACTS_R2", bucket_name: r2Bucket }];
    }
  }

  return merged;
}

function resolveWranglerBin(targetDir) {
  const candidates = [
    resolve(targetDir, "node_modules/.bin/wrangler"),
    resolve(REPO_ROOT, "web/app/node_modules/.bin/wrangler"),
    resolve(REPO_ROOT, "node_modules/.bin/wrangler"),
  ];
  for (const bin of candidates) {
    if (existsSync(bin)) return bin;
  }
  return "wrangler";
}

async function runSmokeCheck(target, domain) {
  if (!domain) return;
  if (target === "docs") {
    const res = await fetch(`https://${domain}/`);
    if (!res.ok) {
      throw new Error(`[deploy-cf] docs smoke check failed: GET https://${domain}/ -> ${res.status}`);
    }
    console.log(`[deploy-cf] smoke OK: https://${domain}/ (${res.status})`);
    return;
  }

  const healthRes = await fetch(`https://${domain}/healthz`);
  if (!healthRes.ok) {
    throw new Error(`[deploy-cf] app smoke check failed: /healthz -> ${healthRes.status}`);
  }
  const cardRes = await fetch(`https://${domain}/.well-known/agent-card.json`);
  if (!cardRes.ok || cardRes.headers.get("a2a-version") !== "1.0") {
    throw new Error(
      `[deploy-cf] app smoke check failed: /.well-known/agent-card.json -> ${cardRes.status}, A2A-Version=${cardRes.headers.get("a2a-version")}`,
    );
  }
  console.log(`[deploy-cf] smoke OK: https://${domain}/healthz & /.well-known/agent-card.json (A2A 1.0)`);
}

export async function deployTarget({
  target,
  dryRun = false,
  domain = "",
  r2Bucket = "",
  skipBuild = false,
  skipSmoke = false,
  env = process.env,
}) {
  const targetDir = resolve(REPO_ROOT, target === "docs" ? "web/docs" : "archive/cf-relay-worker");
  const buildDir = resolve(REPO_ROOT, target === "docs" ? "web/docs" : "web/app");
  const basePath = resolve(targetDir, "wrangler.jsonc");
  const tempDeployConfigPath = resolve(targetDir, ".wrangler.deploy.jsonc");

  if (!existsSync(basePath)) {
    throw new Error(`Missing base config: ${basePath}`);
  }

  if (!skipBuild) {
    console.log(`[deploy-cf] building web/${target}...`);
    execFileSync(process.execPath, [resolve(buildDir, "scripts/build.mjs")], {
      cwd: buildDir,
      stdio: "inherit",
    });
  }

  const baseConfig = parseJsonc(readFileSync(basePath, "utf8"));
  const deployConfig = buildDeployConfig({ target, baseConfig, domain, r2Bucket, env });

  // Write transient gitignored deploy config and ALWAYS remove it in finally.
  writeFileSync(tempDeployConfigPath, `${JSON.stringify(deployConfig, null, 2)}\n`, "utf8");

  try {
    const wranglerBin = resolveWranglerBin(targetDir);
    const wranglerArgs = ["deploy", "--config", tempDeployConfigPath];
    if (dryRun) {
      wranglerArgs.push("--dry-run", "--outdir", ".wrangler/deploy-dry-run");
    }

    console.log(
      `[deploy-cf] ${dryRun ? "dry-run validating" : "deploying"} target=${target} domain=${domain || "<workers.dev>"}`,
    );

    execFileSync(wranglerBin, wranglerArgs, {
      cwd: targetDir,
      stdio: "inherit",
      env: {
        ...env,
        WRANGLER_SEND_METRICS: "false",
      },
    });
  } finally {
    rmSync(tempDeployConfigPath, { force: true });
  }

  if (!dryRun && !skipSmoke && domain) {
    await runSmokeCheck(target, domain);
  }

  return {
    target,
    dryRun,
    domain: domain || null,
    configName: deployConfig.name,
  };
}

function printUsage() {
  console.log(`Usage: node scripts/deploy-cf.mjs [options]

Options:
  --target docs|app|all   Deployment target (default: all)
  --dry-run               Build & validate Cloudflare bundle offline without touching live resources
  --docs-domain <host>    Custom domain for web/docs (or env ANIMUS_DOCS_DOMAIN)
  --app-domain <host>     Custom domain for web/app (or env ANIMUS_APP_DOMAIN)
  --r2-bucket <name>      Optional R2 bucket binding for web/app (or env ANIMUS_R2_BUCKET)
  --skip-build            Skip running target build script
  --skip-smoke            Skip post-deploy HTTPS smoke checks
  -h, --help              Show this help message`);
}

async function main() {
  const opts = parseCliArgs(process.argv.slice(2), process.env);
  if (opts.help) {
    printUsage();
    return;
  }
  const targets = opts.target === "all" ? ["docs", "app"] : [opts.target];
  for (const target of targets) {
    await deployTarget({
      target,
      dryRun: opts.dryRun,
      domain: target === "docs" ? opts.docsDomain : opts.appDomain,
      r2Bucket: target === "app" ? opts.r2Bucket : "",
      skipBuild: opts.skipBuild,
      skipSmoke: opts.skipSmoke,
      env: process.env,
    });
  }
  console.log(`[deploy-cf] completed (${targets.join(", ")}${opts.dryRun ? ", dry-run" : ""})`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((err) => {
    console.error(`[deploy-cf] ERROR: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  });
}
