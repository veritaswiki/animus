# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-04

### Added
- **Cross-Host Multi-ACP Agent Mesh (`animus-acp`, `animus-daemon`, `animus-cli`, Desktop & Web)**:
  - Unified multi-ACP provider registry & discovery across `antigravity`, `claude-code`, `codex`, `pi`, `opencode`, and `custom` with per-provider capability matrices (`streaming`, `mcpHttp`, `jsonSchemaOutput`, `interactiveSteer`, `forkSession`, and unconditional `forbidCustomAgentFlag` enforcement for Antigravity).
  - Cross-host Mesh Control API (`/api/v1/mesh/hosts`, `/api/v1/mesh/hosts/{hostId}/agents`, `/api/v1/mesh/dispatch`, `/api/v1/mesh/sessions/{hostId}/{sessionId}/{action}`) supporting interactive control verbs (`prompt`, `steer`, `interrupt`, `fork`, `attach`, `cancel`) over local UDS, Direct A2A peers, and Cloudflare Outbound Relay WebSockets.
  - Added `animus mesh {hosts,agents,dispatch}` and `animus hot-reload` CLI subcommands over `0600` UDS / authenticated loopback HTTP.
- **AI-Native 4-Layer Cognitive Memory Fabric (`animus-core`, `animus-daemon`, `animus-cli`, Desktop)**:
  - Layer 1 KV-cache-stable Hot Working Attention Frame compiler (`<= 3072 B` hard budget + deterministic SHA-256 `prefixHash` ordering).
  - Layer 2 out-of-repo Episodic Causal Graph (`<profile>/memory/causal-graph.json`, `0600` atomic writes) with dedup/merge, hybrid recall, exponential half-life decay, and protected invariant preservation.
  - Layer 3 Progressive L0/L1/L2 Skill Index (`skill-index.json`, synced automatically with Harness² `c6` genes) and Layer 4 Federated Gated Writeback (`AttributionVerdict::Attributed` + 3-field `LearningEdge`).
  - Wired `GET /api/v1/memory/frame`, `GET /api/v1/memory/graph`, `POST /api/v1/memory/decay` and `animus memory {frame,graph,recall,decay,skills}` directly to `CoreRuntime`.
- **Autonomous Self-Critique, Self-PR & Permanent Fail-Closed UI Visual Gate (`animus-core`, `animus-daemon`, `animus-cli`, Desktop & Web)**:
  - End-to-end `SelfImproveOrchestrator` (`GET/POST /api/v1/evolve/self-improve`, `animus evolve {self-improve,runs}`) scanning transcripts, `RevertTelemetry`, `IMPOSSIBLE.md`, and `arch-check` outputs into isolated git worktree patches verified across 4 mandatory layers (`PrivacyScan`, `ArchCheck`, `UnitAndContractTests`, `ShadowReplay`) with post-reload watchdog auto-revert.
  - Built-in permanent fail-closed UI/UX visual audit gate (`crates/animus-core/src/self_improve/ui_visual_gate.rs` + [`docs/architecture/UI_VISUAL_GATE.md`](docs/architecture/UI_VISUAL_GATE.md)) requiring `1440x900`/`1024x768`/`390x844` × `dark`/`light` real screenshots, passing interactive checks, `P0: 0 / P1: 0`, `<= 3` iteration circuit breaker, and active independent reviewer models (blocking retired `deepseek-v4.1-flash`).
- **Route A Multicall Single Binary, Zero-Restart Hot Reload & Local Security Hardening**:
  - Merged `animus-daemon` into the `animus` Route A Multicall binary (`animus daemon ...` subcommand + `argv[0]` symlink `animus-daemon -> animus` auto-dispatch) while preserving the standalone `<2ms` zero-async `animus-hook`.
  - Atomic zero-downtime `POST /api/v1/hot-reload` incrementing monotonic `generation`, reloading config/genes/skills/ACP providers, and rebuilding signed A2A `AgentCard` caches with fresh ETags.
  - Hardened local daemon transport: `0600` UDS `peer_cred()` same-UID verification, per-boot `0600` `<profile>/run/daemon.token` Bearer authentication (`ANIMUS_LOCAL_AUTH_REQUIRED`), DNS-rebinding (`Host`) & CSRF (`Origin`/`Sec-Fetch-Site`) blocks, RFC 9457 `application/problem+json` errors, and W3C `traceparent` propagation.
- **Native GPU Desktop & Cloudflare Web Mesh Console (`desktop/`, `web/`)**:
  - Desktop Multi-ACP Mesh Workbench, AI Memory Dashboard, Self-PR Evidence Center, and Route A dual-channel updater (`v` / `dev-v`).
  - Web Mesh Console with host/agent switcher, `Prompt`/`Steer`/`Fork` interactive controls, Self-PR 4-layer gate approval cards, 502 error banner, and Clipboard permission-denial fallback—independently verified across 3 rounds of real Chrome visual & interactive audits (`P0: 0, P1: 0`, WCAG AA `>= 4.5:1`, 0px horizontal overflow).
- **Contracts, Supply-Chain & Release Engineering**:
  - Added OpenAPI 3.1 spec (`contracts/openapi/animus-daemon.openapi.yaml`), JSON Schemas (`contracts/schemas/*.schema.json`), and v0.2.0 cross-language golden fixture (`contracts/golden/v02-mesh-memory-evolve.json`).
  - Expanded `scripts/arch-check.sh` to **11 enforceable gates** (`#![forbid(unsafe_code)]`, OpenAPI/JSON Schema validation, and 40-hex commit SHA pinning across all `.github/workflows/*.yml`).
  - Upgraded `.github/workflows/release.yml` and `scripts/install-stable-macos.sh` with Route A Multicall packaging, `zstd -19` (`.tar.zst`) + `.tar.gz` archives, and CycloneDX 1.5 JSON SBOM generation.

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
