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

`scripts/arch-check.sh` runs in `< 1s` locally, in `scripts/dev-ctyun.sh check`, and as the blocking `arch-check` entry job in `.github/workflows/ci.yml` alongside `scripts/privacy-scan.sh --all`, enforcing 8 deterministic architectural gates (plus CI job coverage across Rust, Go/MyGo, and Web/CF):

1. **Rust Crate DAG & `animus-hook` `<2ms` zero-async red line**: verifies `cargo metadata --no-deps --format-version 1` against the unidirectional crate DAG (0 cycles, `animus-daemon` never depends on `animus-hook`) and fails if `cargo tree -p animus-hook --edges normal --locked` contains `tokio|axum|reqwest|hyper|rustls|openssl|ed25519`.
2. **Cargo Workspace dependency governance**: forbids hardcoded `../animus-` / `../` paths in sub-crate manifests and requires `[workspace.dependencies]` (`workspace = true`) for all centralized and shared (`>= 2` crates) third-party dependencies.
3. **Rust production code hygiene**: forbids `.unwrap()`/`.expect()` in non-`#[cfg(test)]` Rust production code and rejects `--agent` CLI flag construction outside the explicit guardrail/diagnostic allowlist.
4. **Desktop Go architecture & purity**: forbids `import "C"` / `// #cgo` across `desktop/`, restricts `ui.Hex(` to `desktop/internal/uiapp/theme.go`, forbids `go func(` in pure view files (`rail.go`, `canvas.go`, `cards.go`, `components.go`, `inspector.go`, `theme.go`), forbids static `"fence-card"` keys, and enforces the Desktop Go internal package DAG.
5. **Web & GenUI security/design invariants**: forbids `allow-same-origin` in `web/app/` runtime code & `TIER2_IFRAME_SANDBOX`, forbids inline `style=` in `web/app/public/index.html` and `web/docs/src/pages.mjs`, enforces fail-closed `security/env.ts` delegation in `crypto.ts` and the Worker (forbidding bare `ENVIRONMENT !== "production"`), and forbids `account_id`/`zone_id`/`routes`/`.cloudflareaccess.com` in tracked `wrangler.jsonc`.
6. **Cross-language Golden Contract SSOT**: validates all 5 `contracts/golden/*.json` fixtures exist as valid non-empty JSON and confirms Rust (`golden_contracts.rs`), Go (`golden_test.go`), and TS (`golden-contracts.test.ts`) test suites all exist and reference all 5 fixtures.
7. **Product version SSOT**: verifies root `Cargo.toml` `[workspace.package].version` matches `desktop/cmd/animus-desktop/main.go`, `desktop/mygo.config.ts` (stable & `-dev.N`), `web/app/package.json`, `web/docs/package.json`, and `web/app/src/shared/a2a.ts` (`ANIMUS_VERSION`).
8. **Anti-God-File production line ceiling & monotonic ratchet**: enforces `<= 750` production lines across Rust, Go, TS, and JS, locking 5 pre-existing schema/engine files to a strictly non-growing ratchet list (stale exemptions fail once a file shrinks `<= 750` LOC).

Alongside `scripts/arch-check.sh`, `.github/workflows/ci.yml` and `.github/workflows/deploy-web.yml` enforce `scripts/privacy-scan.sh --all`, `mygo vet .`, `CGO_ENABLED=0 go test -count=1 ./...`, `go test -race -count=1 ./...`, `CI=true npm run check` (strict `tsc --noEmit` across `src/` and `tests/` via `tsconfig.check.json`), and `node scripts/deploy-cf.mjs --target all --dry-run`.

## Consequences

- **Positive**: Security invariants and architectural boundaries become self-enforcing CI checks instead of tribal knowledge.
- **Positive**: Local developers can run `bash scripts/arch-check.sh` in under a second before pushing, getting identical feedback to CI.
- **Trade-off**: Introducing a new cross-crate dependency or exceeding a file-size ratchet requires an explicit ADR update rather than silent accumulation.
