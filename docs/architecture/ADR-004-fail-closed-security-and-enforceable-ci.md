# ADR-004: Fail-Closed Security Invariants and Enforceable CI Architecture Gates

- **Status**: Accepted
- **Date**: 2026-12-03
- **Scope**: `crates/`, `desktop/`, `web/`, `scripts/arch-check.sh`, `scripts/privacy-scan.sh`, `.github/workflows/`

---

## Context

Phase 1 security and governance audits surfaced concrete fail-open defects, crash vectors, and blind spots in CI enforcement:

1. **Fail-Open Hub signing fallback**: `web/app/src/worker/security/crypto.ts:540` checked `env.ENVIRONMENT !== "production"`, silently generating ephemeral keys if `ENVIRONMENT` was unset (`undefined`) or differently cased (`"Production"`), contradicting `access.ts` which defaults to `"production"`. Similarly, Rust `animus-daemon/src/state.rs:545` skipped attestation verification when `hub_pub_key_b64` was `None`.
2. **Nonce exhaustion DoS before signature verification**: `animus-daemon/src/state.rs:515` inserted the one-time approval `nonce` into `consumed_nonces` *before* verifying the `HubApprovalAttestation` signature, allowing an unauthenticated caller with a forged signature to burn a valid nonce and lock out the real approver (`409 Conflict`).
3. **Multibyte UTF-8 panic in daemon approval creation**: `animus-daemon/src/state.rs:407` sliced `&diff_content[..2048]` directly by byte offset, panicking the daemon process whenever a multibyte UTF-8 character straddled byte 2048.
4. **Channel isolation & credential boundary leaks**:
   - `animus-hook` silently fell back to `Channel::Stable` on invalid `ANIMUS_CHANNEL` and skipped `ensure_isolated`.
   - `animus-daemon` skipped `ensure_outside_repo` and `channel.mode == spec.channel` checks.
   - `animus-acp` `SCRUB_ENV` missed `GEMINI_`/`AUTH` and let `explicit_overrides` bypass sensitivity checks.
   - `PostToolUse` secret-file redaction missed `<profile>/secrets/vault.toml`.
   - `web/app/public/index.html:129` contained inline `style="margin:0;"` violating `APP_SPA_CSP` (`style-src 'self'`), and `genui.js` leaked unbounded `window.message` listeners.
   - `scripts/install-stable-macos.sh` overwrote `~/.local/bin/animus*` without backing them up, causing `--rollback` to desynchronize desktop vs daemon binaries.
5. **CI enforcement blind spots**:
   - `.github/workflows/ci.yml` ran `web/app` checks without `npm install`, causing `check.mjs` to silently skip `tsc --noEmit`; `tsconfig.json` excluded `tests/` (2,187 LOC unchecked).
   - `ci.yml` omitted `mygo vet .` and `go test -race ./...` (only `release.yml` ran `mygo vet`).
   - No automated script enforced Rust/Go dependency DAGs, `animus-hook` zero-async red line, cross-language version parity, or God-File size ratchets.

## Decision

### 1. Mandatory Fail-Closed Security Invariants

1. **Production Environment Detection (`isProductionEnv`)**:
   - Both `access.ts` and `crypto.ts` MUST share a single `isProductionEnv(env)` helper in `web/app/src/worker/security/env.ts` that defaults missing/blank `ENVIRONMENT` to `"production"` (fail-closed) and normalizes case.
   - Private key material in memory cache keys MUST use a SHA-256 digest fingerprint rather than storing raw PKCS#8 strings as map/cache keys.
   - In `animus-daemon`, if an approval request carries an `attestation` while `hub_pub_key_b64` is `None`, verification MUST **reject** (fail-closed) rather than silently succeed.
2. **Verify-Before-Consume Nonce Ordering**:
   - `DaemonState::decide_approval` MUST validate approval existence, expiration, `diffSha256`, `nonce` match (without inserting), and cryptographic `HubApprovalAttestation` signature **before** mutating `consumed_nonces` or approval state.
3. **UTF-8 Safe Truncation Everywhere**:
   - Direct byte slicing (`&s[..N]`) on untrusted/user UTF-8 strings is forbidden. All truncation MUST use `animus_protocol::security::truncate_utf8_bytes`.
4. **Defense-in-Depth Credential Hygiene**:
   - All child-process environment scrubbing MUST call `animus_protocol::security::scrub_env`, which blocks `ANIMUS_SECRET_*`, `GEMINI_*`, `AUTH`, `CF_ACCESS`, `CLOUDFLARE_*`, `OPENAI_*`, `ANTHROPIC_*`, `AWS_*`, `GITHUB_*`, `SECRET`, `TOKEN`, `API_KEY`, `PASSWORD`, `PRIVATE_KEY`, `CREDENTIAL`, `COOKIE` — including inside `explicit_overrides`.
   - `animus_protocol::hook::evaluate_post_tool_use` MUST redact tool invocations targeting `vault.toml` alongside `relay-ed25519.key`, SSH keys, `credentials.json`, and `.env`.
   - Outbound HTTP clients (including `A2aClient`) MUST configure explicit finite timeouts and `.no_proxy()` parity unless proxy env is intentionally requested.
5. **Tier 2 Untrusted Sandbox Lifecycle**:
   - Web SPA uses a single delegated `window.message` listener + `Map` keyed by `HTMLIFrameElement` (evicting disconnected iframes), `sandbox="allow-scripts"` (strictly forbidding `allow-same-origin`/`allow-top-navigation`/`allow-popups`), and zero inline `style=` in SPA HTML.
   - Desktop `widget.Host` enforces `Untrusted: true`, strict CSP (`default-src 'none'; ... form-action 'none'; base-uri 'none'; object-src 'none'`), escapes `</script>` in template scripts, and destroys replaced `*mygo.WebView` instances on ID reuse.

### 2. Enforceable Architecture Gate (`scripts/arch-check.sh`) & CI Hardening

Wave 1 lands a single deterministic gate script `scripts/arch-check.sh` (supporting `--fast` for local/pre-commit and full mode for CI, `release.yml`, and `dev-ctyun.sh check`) enforcing 12 automated invariants:

1. **Privacy & zero personal Wrangler config**: invokes `scripts/privacy-scan.sh --all` (extended to block `.wrangler.deploy.jsonc`) and rejects `account_id`/`zone_id`/`routes`/`.cloudflareaccess.com` in tracked `**/wrangler.jsonc`.
2. **Rust Crate DAG & `animus-hook` zero-async red line**: verifies `cargo metadata --no-deps` against the allowed DAG matrix, forbids `path = "../"` in sub-crate manifests, and fails if `cargo tree -p animus-hook --edges normal` contains `tokio|reqwest|hyper|axum|rustls|openssl|tokio-tungstenite|ed25519`.
3. **Desktop Go zero-CGO & package DAG**: forbids `import "C"`/`// #cgo` and verifies `go list` internal imports match the Desktop DAG table.
4. **Zero `--agent` flag construction**: rejects any production code/script/template assembling `--agent` for `agy` (allowlisting only the rejection guards and `doctor` diagnostics).
5. **Tier 2 & Frontend XSS/CDN/CSP guard**: forbids `innerHTML`/`outerHTML`/`insertAdjacentHTML`/`document.write`, forbids `allow-same-origin`/`allow-top-navigation`/`allow-popups` in sandboxes, forbids external `http(s)://` `<script>`/`<link>`/`@import`, and forbids inline `style=`/`on*=` in `web/app/public/index.html`.
6. **Worker fail-closed env check**: forbids bare `env.ENVIRONMENT !== "production"` / `=== "production"` outside `security/env.ts`.
7. **Cross-language version SSOT**: verifies `Cargo.toml` `[workspace.package].version` matches `web/app/package.json`, `web/docs/package.json`, and `desktop/mygo.config.ts` (and matches Git tag `vX.Y.Z` in `release.yml`).
8. **Golden Contract parity**: validates JSON syntax of `contracts/golden/*.json` and runs Rust/Go/TS golden test suites in full mode.
9. **Dual-channel physical isolation**: cross-checks `scripts/{dev-ctyun,install-stable-macos}.sh` and `desktop/mygo.config.ts` against `contracts/golden/channel-specs.json`.
10. **Strict TypeScript checking (including `tests/`)**: `CI=true` MUST hard-fail if `tsc` is missing; `ci.yml` installs `web/app` dependencies and typechecks both `src/` and `tests/`.
11. **Zero phantom `.env.example` variables**: every non-comment key in `.env.example` must be referenced in repo code, scripts, or workflows.
12. **God-File size & cleanliness ratchet**: enforces production file line ceilings (ratchet list only shrinks), forbids `.unwrap()` in non-test Rust production code, forbids `go func(` in pure Desktop view files, and requires `mygo vet .` + `go test -race ./...` in `ci.yml`.

## Consequences

- **Positive**: Security invariants and architectural boundaries become self-enforcing CI checks instead of tribal knowledge.
- **Positive**: Local developers can run `scripts/arch-check.sh --fast` in seconds before pushing, getting identical feedback to CI.
- **Trade-off**: Introducing a new cross-crate dependency or exceeding a file-size ratchet requires an explicit ADR update rather than silent accumulation.
