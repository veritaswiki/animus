# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1] - 2026-12-03

### Fixed
- **Release Infrastructure**: Migrated Apple Silicon release builds (`build-rust` `aarch64-apple-darwin` and `build-desktop-macos` MyGo `Animus.app`) from retired `macos-14` runners to supported `macos-15` runners and added `COPYFILE_DISABLE=1` for clean macOS tarballs.

### Included from v0.1.0
- Full initial public release of Animus: Rust workspace (`animus-daemon`, `animus-hook`, `animus` CLI, `animus-core`, `animus-acp`, `animus-protocol`), MyGo v0.9.1 native GPU `Animus.app` (darwin/arm64, zero-CGO), Google A2A `v1.0.1` + Cloudflare Relay Hub (`web/app`) and zero-CDN docs (`web/docs`).

## [0.1.0] - 2026-12-03

### Added
- **Rust Core Engine & CLI (`animus-protocol`, `animus-core`, `animus-cli`)**:
  - Strict dual-channel isolation (`dev`: `~/.animus-dev/`, `127.0.0.1:17421` vs `stable`: `~/.animus/`, `127.0.0.1:17420`) with out-of-repo profile governance and `0700`/`0600` permission enforcement.
  - Harness² `c1..c8` SHA-256 CAS gene store, `<= 3 KB` always-on hot compiler with one-in-one-out guard, and dual-speed self-evolution engine (`Kill Date`, causal `AttributionVerdict` gate, `RevertTelemetry` step-down, `Polish & Prune`, `IMPOSSIBLE.md`).
  - FreeHand four-track context engine (`.animus/working_context.md`, out-of-workspace CAS traces with `UiArtifactRef`-only trajectory invariant, append-only human `journal.jsonl`, progressive skills, spill + UTF-8 middle truncation, `[animus-meter]`).
  - Heterogeneous DAG scheduler (`CodeNode` + `AgentNode`), 5-field `UnitReworkTicket` with 3-round circuit breaker, 3-field `LearningEdge`, Varlock `@secret:<name>` credential proxy (`SCRUB_ENV` + allowlist signing + redaction), and Data-Plane `0600` UDS MCP gateway.
  - `animus` CLI (`doctor`, `channel`, `init-profile`, `mcp`, `evolve`, `context`, `rollback`).
- **Antigravity ACP, Hooks, Daemon & A2A v1.0.1 (`animus-acp`, `animus-hook`, `animus-daemon`)**:
  - Isolated `agy acp --stdio --process-per-session` warm pool and headless evaluation runner with hard `--agent` prohibition and `SCRUB_ENV` scrubbing.
  - Ultra-low-latency `<2ms` fail-safe `animus-hook` covering all 6 Antigravity lifecycle hooks including Always-On GenUI `Stop` gate with `continuationActive` anti-loop guard.
  - Dual-transport `animus-daemon` (`0600` UDS + localhost HTTP+SSE), Control Plane Streamable HTTP `/mcp` hard-capped at `<= 2` tools (`animus_render_ui`, `animus_control`), Guarded HITL approval API with `diffSha256`/nonce anti-replay and Hub EdDSA attestation verification, Google A2A `v1.0.1` (`A2A-Version: 1.0`, `/.well-known/agent-card.json` JCS/JWS, PascalCase JSON-RPC + HTTP+JSON+SSE), and NAT-traversal outbound WebSocket connector to Cloudflare Relay.
- **Native GPU Desktop Studio (`desktop/`, MyGo v0.9.1, `CGO_ENABLED=0`)**:
  - Adaptive light/dark three-pane GPU Studio for Apple Silicon macOS (`Animus.app` / `wiki.veritas.animus` and `Animus Dev.app` / `wiki.veritas.animus.dev`).
  - Native GPU Tier 1 renderer for all 7 `CardSchema` blocks (`summary`, `kpi_row`, `compare_table`, `diff_approval` via Zed-style `editor.DiffView` with `HunkActions`, `dag_status`, `code_block`, `action_bar`) and sandboxed Tier 2 `ui.WebView(Untrusted)` over `widget://<id>/` with zero-egress CSP and `CapturePage()` visual self-check.
  - 4-tab inspector (`Context & Meter`, `Self-Evolution`, `A2A Fleet`, embedded Ghostty VT `Terminal`) and channel-isolated updater with N-1 rollback tracking.
- **Web Docs & Cloudflare A2A Relay Control Plane (`web/docs`, `web/app`)**:
  - Zero-CDN static documentation portal (`animus.wiki`, 7 pages) and Cloudflare Workers + SQLite Durable Objects A2A `v1.0.1` Relay & mobile/desktop web console (`app.animus.wiki`) with WebSocket Hibernation, Epoch Fencing (`4001`), CF Access JWKS verification, 30s single-use WS tickets, cross-harness ACL + `jti`/`b256` replay defense, and zero-pollution `scripts/deploy-cf.mjs`.
- **Security & Release Infrastructure**:
  - Three-tier anti-leakage gate (`scripts/privacy-scan.sh`), `scripts/install-stable-macos.sh` with `SHA256SUMS` verification and atomic `/Applications/Animus.prev.app` rollback, and gated SemVer Release workflow.
