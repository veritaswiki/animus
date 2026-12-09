# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.7.2] - 2026-12-09

### Added
- **Embedded Web Console in `animus-daemon` (`crates/animus-daemon`, `web/app`, `web/shared`)**: Retired `animus-ui-gpui` and unified `web/app/public` + `web/shared` directly inside `animus-daemon` via compile-time asset embedding (`build.rs` + `web_ui.rs`) with SHA-256 ETag/304 caching, strict CSP/COOP/CORP headers, traversal-safe path normalization, scoped local auth cookies, Ed25519 approval crypto (`web/app/src/shared/approval-crypto.ts`), and daemon route parity tests.
- **Zero-Relay Direct P2P Mesh & NOEMA E2EE (Waves 1-A–1-D)**: Implemented direct peer-to-peer mesh without requiring a cloud relay, including identity deduplication and static `[[peers]]` config (Wave 1-A), Ed25519 peer JWT authentication and modular `security_mw` walls (Wave 1-B), direct A2A mesh execution and peer approvals (Wave 1-C), and direct NOEMA E2EE transport, `peer_bind_addr` listener, `/.well-known/agent.json` discovery, and `animus peer` CLI commands (Wave 1-D).
- **Kernel K1 Session Persistence & Runtime Capabilities (`animus-daemon`, `animus-cli`, `animus-core`)**: Added atomic `SessionState` persistence with restart recovery, interactive `animus chat` CLI, OpenAI-compatible MCP tool bridge (`openai_compat/mcp_bridge.rs`) with bounded file-read tools, phase-locked context/skill injection (`context_inject.rs`), and structured daemon logging (`logging.rs`).

### Changed & Fixed
- **Full-Workspace Security & Async Hygiene Hardening**: Hardened `fs_util`, `context`, `skills`, `memory`, `noema`, `secret-proxy`, `mcp-gateway`, `self-improve`, `hook`, `acp`, `cli`, and `daemon` against symlink/TOCTOU escapes, path traversal, unbounded file/stream reads, ACP version-probe pipe deadlocks, and SSRF/smuggling vectors; offloaded blocking persistence/hot-reload/transcript I/O to `spawn_blocking` and zeroized Ed25519 key material and secrets.
- **Repository Consolidation & Modularity**: Archived the optional Cloudflare Relay Worker under `archive/cf-relay-worker` (decoupled from default CI), split `security_mw.rs` into focused submodules (`host_origin`, `local_auth`, `peer_wall`, `problem`) under the LOC ceiling, and removed unused dead exports (`feature_flags`, `animus_core::dag`).

## [0.7.1] - 2026-12-08

### Fixed
- **macOS GPUI Blank Text Rendering (`animus-ui-gpui`)**: Enabled `gpui`'s `font-kit` feature unconditionally on `target_os = "macos"` so `MacPlatform` initializes `MacTextSystem` (CoreText) instead of falling back to `NoopTextSystem`, and added a fail-closed `CoreText.framework` linkage check to `scripts/bundle-gpui-macos-app.sh` and `.github/workflows/release.yml`.
- **macOS Upgrade Backup Pollution (`scripts/install-stable-macos.sh`)**: Moved the atomic rollback app backup out of `/Applications/Animus.prev.app` into `~/.animus/backups/Animus.prev.app.bak` (chmod `0700`) with hidden staging paths and automatic cleanup of legacy `/Applications/Animus.prev.app`, eliminating duplicate `Animus` / `Animus.prev` entries in Finder, Launchpad, and Spotlight while preserving `--rollback`.

## [0.7.0] - 2026-12-08

### Added
- **OpenAI-Compatible Direct LLM Executor & Tiered Model Routing (`animus-protocol`, `animus-acp`, `animus-daemon`, `animus-cli`)**: Added built-in `openai-compat` provider (`AcpProviderKind::OpenAiCompat`) supporting direct HTTP `/chat/completions` execution against OpenAI-compatible gateways (e.g. local Magpie) with role/tier routing (`routes`, `default_tier`, per-session & per-turn `model_tier`/`model`/`reasoning_effort` overrides), multi-turn history, workspace-scoped tool calling (`read_file`, `write_file`, `list_dir`, `run_command`), bounded streaming, redirect blocking, Varlock `@secret:` validation, and API key redaction.
- **Pluggable Runtime SPIs & Linux Auto-Update**: Added hot-swappable `ArcSwap` `MemoryProvider` (including first-class Norma HTTP/MCP SPI), `SecretProvider` (Clavis gateway alignment), and `IdentityProvider` SPIs, plus Linux isolated auto-update with atomic rollback and systemd integration.

### Changed & Fixed
- **Security & Reliability Hardening (Rust L1 0-Error Ratchet + OWASP AST10)**: Enforced 12/12 architecture gates including self-contained Rust L1 security ratchet, hardened SSRF/redirect/OOM/path-traversal/command-injection boundaries across `noema`, `memory`, `secret-proxy`, `identity`, `mcp-gateway`, `acp`, and `daemon`, and modularized monolith files under the Anti-God-File LOC ceiling.
- **Web & GPUI Runtime Polish**: Wired live daemon rollover, SSE resync and WebSocket backoff reconnect in `web/app`, removed GPUI `demo_snapshot` fallback, and aligned `DESIGN.md` v2.0 3-theme tokens.

## [0.6.1] - 2026-12-05

- **Four Design Skills Craft Pass (GPUI + Web)**: Converged Swiss/Operate Obsidian Dark & Warm Ceramic Light tokens, removed AI-template patterns (eyebrows, middle-dot concatenations, one-sided bars, nested cards), achieved 0 `impeccable detect` findings, and verified `web/app` + `web/docs` with `impeccable shot` visual QA.

## [0.6.0] - 2026-12-05

### Added & Changed
- **Pure Rust 120fps GPUI Desktop Workbench (`crates/animus-ui-gpui`)**: Shipped the native GPUI desktop command workbench directly sharing `animus-protocol` types with 6 interlinked live visualization views (Field & Living Mitosis Topology, 4-Layer Cognitive Memory Inspector, Multi-ACP Workbench, DAG & Self-PR Evolution Pipeline, Inline Diff Approvals & Tier 1 `CardSchema` Renderer, Security/Cipher & Observability Console), Obsidian Dark & Warm Ceramic Light dual themes, and a bilingual `Cmd+K` command palette.
- **macOS GPUI Release Bundle & Background Auto-Updater**: Updated `.github/workflows/release.yml` to build and sign the native GPUI `Animus.app` on `macos-15` (`aarch64-apple-darwin`) via `scripts/bundle-gpui-macos-app.sh`, and added `scripts/animus-autoupdate-macos.sh` with a macOS `LaunchAgent` (`wiki.veritas.animus.autoupdate`) for verified automatic updates with atomic rollback.
- **39-Principle Engineering Hardening, 10x–66x Hotspot Optimizations & Zero-Entropy Consolidation**: Added `crates/animus-core/src/resilience.rs` (I/O vs CPU admission control, lock-free adaptive rate limiting, latency percentiles, backpressure), `crates/animus-protocol/src/feature_flags.rs`, `web/app/src/worker/lib/effect-result.ts`, 90-pair WCAG AA contrast tests, large-scale `--release` stress test suites (`10k` causal edges, `50k` audit/SSE events, `10k` diff lines, `100k` palette queries), and SSOT consolidation across `animus-protocol`.

## [0.5.0] - 2026-12-04

### Changed & Fixed
- **Architectural UI Redesign (`gemini-frontend-design`)**: Rebuilt both Native GPU Desktop (`desktop/`) and Web Workspace (`web/app/`) with Warm Architectural Paper (`#F7F6F2` / `#1D4ED8`) and Deep Obsidian Ink (`#111110` / `#4F8CFF`) palettes, 3-tier typography (`>= 13px–15px`), sentence-case labels, hairline section dividers, centered empty-session welcome stage with executable starter prompts, and de-cluttered composer dock.
- **Zero-Latency Answering Feedback & Live Stopwatch**: Added 0ms immediate assistant turn mounting, 200ms live elapsed stopwatch, real-time phase transitions (`Connecting` -> `Thinking` -> `Running tool` -> `Responding` -> `Awaiting approval`), real session hydration/deletion/auto-titling, and genuine `Stop` cancellation (`POST /api/v1/sessions/{id}/cancel`) terminating both ACP turns and external CLI subprocesses.
- **Permission Self-Deadlock Fix & Inline Approval Gate**: Auto-allowed Animus control-plane tools (`animus_render_ui`) and safe read-only workspace/shell inspections while broadcasting `ApprovalRequested` SSE events and rendering one-click inline `Approve` / `Deny` gates directly inside the conversation stream.
- **Multi-Provider Live Streaming & Workspace Git Changes API**: Routed `POST /api/v1/sessions/{id}/prompt` across `Antigravity`, `Pi`, `Codex` (`--skip-git-repo-check`), and `Claude Code` with live UTF-8 chunk streaming, honest binary/auth readiness probing, and read-only `GET /api/v1/workspace/changes`.

## [Unreleased]

## [0.4.1] - 2026-12-04

### Fixed
- **Antigravity (`agy 1.5.22`) ACP Dual-Case Wire Compatibility (`animus-acp`, `animus-daemon`)**:
  - Replaced fragile `#[serde(alias = "...")]` deserializers across ACP wire payloads (`initialize`, `session/new`, `session/prompt`, `session/request_permission`, and `HeadlessUsage`) with duplicate-key-tolerant dual-case JSON deserialization (`crates/animus-acp/src/wire.rs`) so coexisting `camelCase` and `snake_case` keys returned by `agy 1.5.22 acp` (such as `loadSession` + `load_session`, `sessionCapabilities` + `session_capabilities`, and `mcpCapabilities` + `mcp_capabilities`) parse cleanly without `duplicate field` errors.
  - Hardened `session/update` and `session/request_permission` extractors to accept both `camelCase` and `snake_case` variants across all fields (`session_update`, `tool_call_id`, `tool_name`, `raw_input`, `raw_output`, `config_options`, `current_mode_id`, `available_commands`).
  - Added regression coverage with the verbatim `agy 1.5.22` `initialize` wire frame, full dual-case/snake-case unit tests, and an opt-in live `agy` `AcpClient::initialize()` smoke test.

## [0.4.0] - 2026-12-04

### Added

#### 1. Live Multi-Turn ACP Autonomous Execution Engine (PR #33 — `animus-acp`, `animus-protocol`, `animus-daemon`, `animus-cli`)
- **Closed All 6 ACP Execution Gaps**:
  - **HITL Permission Bridge**: Replaced unconditional ACP tool-call auto-approval with `PermissionBridge` + `PendingApprovalQueue`, routing `session/request_permission` into `animus-daemon`'s approval queue (`/api/v1/approvals`) with interactive allow/deny resolution and fail-closed timeout handling.
  - **Activity-Based Idle & Max-Turn Timeouts**: Upgraded ACP turn timeout accounting from rigid wall-clock cutoffs to activity-based idle timers (`idle_timeout_secs`) paired with a hard safety ceiling (`max_turn_secs`) so long-running streaming tool turns never prematurely abort.
  - **Persistent Multi-Turn Sessions & Live SSE Streaming**: Added `PersistentAcpSession` with live incremental `DaemonStreamEvent` SSE emission (`thinking_delta`, `thinking_summary`, `tool_activity_group`, token chunks) across consecutive turns without respawning the child agent process.
  - **Autonomous Goal Loop (`animus goal`)**: Implemented `GoalLoopRunner` (`POST /api/v1/mesh/goals`, `animus goal`) executing iterative plan-act-verify cycles with completion-predicate verification, max-iteration circuit breakers, and live progress streaming.
  - **Real `Steer` & `Interrupt` Control Verbs**: Wired `POST /api/v1/mesh/sessions/{hostId}/{sessionId}/{steer|interrupt}` directly into active `PersistentAcpSession` handles to inject mid-turn steering directives or cleanly cancel active ACP turns.
  - **Official `animus acp login|status` & Parallel Locus Execution**: Added `animus acp {login,status}` provider credential diagnostics/onboarding and wired `NoemaFieldSupervisor` to dispatch real parallel ACP execution across concurrent Loci.

#### 2. Native Android Kotlin + Jetpack Compose App & Signed Universal APK (PR #31 — `android/`, `.github/workflows/`)
- **Full Native Android Client (`wiki.veritas.animus` / `wiki.veritas.animus.dev`)**:
  - Built an idiomatic Kotlin + Jetpack Compose Material 3 client with dual-channel product flavors (`stable` vs `dev`), bilingual `zh-CN`/`en` localization, light/dark neutral tokens, persistent sessions, live SSE streaming, 4-panel context workbench, Guarded HITL approval cards, and offline Demo simulation engine.
  - Added automated Android CI (`Android Kotlin (test, lint, debug APK)`) and Release APK signing/packaging (`Animus-v0.4.0-android-universal.apk`) with `aapt2` badging verification, `apksigner` certificate checks, and CycloneDX 1.5 SBOM coverage.

#### 3. Official Flagship Website & 8-Chapter Bilingual Computer-Systems Textbook (PR #32 — `web/docs/`)
- **Flagship Portal & Complete Bilingual Textbook (`animus.wiki`)**:
  - Rebuilt `animus.wiki` as a zero-CDN static flagship portal featuring a 4-platform download matrix (macOS Apple Silicon, Android APK, Linux/macOS Rust multicall, Cloudflare Edge Web Console), panoramic architecture topology SVG, and an **8-chapter bilingual (`zh-CN`/`en`) computer-systems textbook** covering Animus runtime architecture, Polycentric Field & Living Mitosis, Sovereign Cipher (NSRP v1), 4-layer Cognitive Memory Fabric, Multi-ACP Mesh, Guarded HITL & Security, Native GPU/Android Clients, and Release Engineering.
  - Verified across **3 independent rounds of `Gemini 4 Carbon (High)` 2x Retina visual & interactive audits**, achieving final **`APPROVED — P0: 0, P1: 0, P2: 0`** sign-off.

#### 4. Brand Unification to Animus (PR #30 — Full-Stack)
- **Unified Public Naming & Dual-Route Compatibility**:
  - Unified user-facing brand copy, CLI help, Desktop/Web/Android UI labels, documentation, and OpenAPI descriptions under **Animus** (**Animus Polycentric Field** & **Animus Sovereign Cipher**), while preserving strict backwards-compatible `/api/v1/noema/*` routes, `noema-cipher/v1` wire identifiers, and `<profile>/noema/root-identity.json` keystore paths alongside `/api/v1/field/*`.

## [0.3.0] - 2026-12-04

### Added

#### Milestone 1: Project `NOEMA` — Self-Named Polycentric Autonomous Intelligence Field
- **First-Principles Manifesto & Cross-Language Wire SSOT (`animus-protocol`, `contracts/`, `docs/architecture/NOEMA_MANIFESTO.md`)**:
  - Published [`docs/architecture/NOEMA_MANIFESTO.md`](docs/architecture/NOEMA_MANIFESTO.md) articulating the self-named **`NOEMA`** polycentric autonomous intelligence field—replacing brittle single-master / static-bearer assumptions with fluid sovereignty (`Prime ↔ ActingPrime ↔ Shadow ↔ Fork ↔ Draining ↔ Standby ↔ Retired`), unbounded parallel Loci, Living Mitosis zero-downtime hot upgrades, and relay-blind `NOEMA-CIPHER v1` (NSRP) end-to-end encryption.
  - Added canonical wire contracts (`crates/animus-protocol/src/noema{,.rs,/cipher.rs,/mitosis.rs}`), JSON Schema (`contracts/schemas/v03-noema-field-cipher.schema.json`), OpenAPI 3.1 `/api/v1/noema/*` endpoints, and the 7th cross-language Golden Contract vector (`contracts/golden/v03-noema-field-cipher.json`) verified across Rust, Go, and TypeScript (`[7/7]`).
- **`NOEMA-CIPHER v1` (`noema-cipher/v1` / NSRP) Relay-Blind Cognitive Cryptography & `animus noema` CLI (`animus-core`, `animus-cli`)**:
  - Implemented out-of-repo `0700`/`0600` zeroized `FieldRootKeystore` (`<profile>/noema/root-identity.json`) with Ed25519 + X25519 `NoemaKeypair` derivation (`field_root_id = noema-field-<16hex>`), offline arbitrary-depth `LocusLineageCert` recursive delegation enforcing mathematical monotonic capability attenuation (`is_subset_of`), and `revocationEpoch` validation.
  - Built mutual ephemeral X25519 + Ed25519 NSRP handshakes (`noema-handshake-init-v1` / `noema-handshake-ack-v1`) with reserved post-quantum `hybrid_pq_kem_slot` (`ml-kem-768-slot-reserved`), HKDF + `ChaCha20-Poly1305` Double Ratchet with automatic X25519 DH rekey rotations (`DEFAULT_DH_RATCHET_INTERVAL = 16`), RFC 8785 JCS cognitive prefix AAD binding (`cognitive_prefix_hash`, `fencing_epoch`, `ratchet_step`, `task_lineage_hash`), encrypted cognitive checkpoint export/merge, and zero-network `animus noema cipher-selftest` blocking 5 adversarial attack classes (replay, stale epoch, prefix drift, cross-locus crosstalk, ciphertext/AAD tampering).
  - Added `animus noema {topology,spawn,promote,retire,mitosis,cipher-selftest}` CLI commands supporting unbounded `--count`, `--role fork|shadow|standby`, `--os-process`, and `--simulate-failure`.
- **Unbounded Parallel Loci, Fluid Sovereignty Promotion & Living Mitosis Zero-Downtime Hot Upgrade (`animus-daemon`, `animus-hook`, `desktop/`, `web/`, `scripts/`)**:
  - Built `NoemaFieldSupervisor` (`crates/animus-daemon/src/noema/`) supporting dual-substrate parallel Loci—verified with **10 concurrent parallel real-port listeners** (`127.0.0.1:0`) and isolated real OS child daemon subprocesses (`spawn_os_process: true`) with clean `SIGTERM` reaping (zero zombies)—plus arbitrary Locus promotion to `Prime` governed by strictly monotonic Fencing Epochs and Ed25519-signed `SovereigntyLease` (`noema-sovereignty-lease-v1`).
  - Implemented `MitosisHotUpgradeOrchestrator` executing the 7-stage zero-downtime Living Mitosis lifecycle (`Preparing` → `ShadowSpawning` → `CheckpointStreaming` → `ShadowVerifying` → `ShadowActingPrime [Epoch E+1]` → `PrimaryUpgrading` → `DeltaSyncBack` with fresh X25519 DH rotation → `PrimaryReclaimed [Epoch E+2]`) verified at **`27ms` live handoff / `0` dropped requests**, and fail-closed `RolledBackToShadow` automatic recovery verified at **`26ms` candidate-failure rollback / `0` dropped requests**.
  - Exposed all 7 `/api/v1/noema/*` daemon control routes behind DNS-rebinding/CSRF/Bearer guards, `<2ms` zero-async `animus-hook` `ANIMUS_NOEMA_LOCUS_ID` → `X-Animus-Noema-Locus` propagation, strictly relay-blind Cloudflare Workers + Durable Objects NSRP routing (`POST /api/noema/envelopes`, zero decryption keys, automatic `ciphertextB64`/`nonceB64` log redaction), MyGo native GPU Desktop NOEMA Workbench, `/docs/noema/` documentation page, and `launchctl kickstart -k` automatic daemon reload + health verification in `scripts/install-stable-macos.sh`.

#### Milestone 2: Flagship UI/UX & Full-Stack Bilingual i18n Upgrade (`animus-protocol`, `animus-daemon`, `desktop/`, `web/`)
- **Structured Thinking/Tool Stream Protocol & Channel-Isolated Preferences API**:
  - Extended `DaemonStreamEvent` backwards-compatibly with `thinking_delta`, `thinking_summary`, and `tool_activity_group` (`ToolActivityStep` across `read` / `edit` / `exec` / `test` / `search` / `mesh`) alongside `UiPreferences` / `UiPreferencesPatch` (`language`, `theme`, `thinkingDisplay`, `inspectorVisible`) across Rust, Go (`desktop/internal/protocol`), TypeScript (`web/app/src/shared/preferences.ts`), `contracts/golden/daemon-api.json`, and OpenAPI 3.1.
  - Mounted channel-isolated `GET /api/v1/preferences` and `PATCH /api/v1/preferences` on `animus-daemon` (atomic `0600` `<profile>/preferences.json` across `dev`/`stable`), `desktop/internal/daemon` (online sync + atomic `0600` offline fallback), and Cloudflare `RegistryDO` SQLite (`ui_preferences` table).
- **Dynamic Web `import()` & Centralized Go `zh-CN`/`en` Bilingual i18n, Zero-FOUC Persistence & Restrained 5-Section Settings (`⌘,`)**:
  - Shipped synchronous `en` fallback with true on-demand dynamic `import()` lazy locale loading (`zh-CN.js`) in `web/app/` and `web/docs/`, paired with external zero-FOUC `boot.js` pre-paint hydration (zero inline `<script>`).
  - Built centralized pure-Go `desktop/internal/i18n` bilingual catalogs (`system` / `zh-CN` / `en`) with automated parity tests verifying 100% key parity, placeholder parity, and zero foreground engineering jargon across Web and Desktop.
  - Designed a restrained, searchable 5-section Settings center (`⌘,` & left-rail gear) across Web and Desktop (Appearance & Language with live zero-restart switching, Output & Thinking, Connection & Channel, Safety & Approvals, and collapsed-by-default Advanced details).
- **`90/10` Neutral Minimalist Zero-Pill Aesthetic & `74.94 KiB` Initial Bundle Budget**:
  - Unified WCAG AA light/dark neutral palettes with monochrome geometric SVG iconography (zero Emoji), single-owner color tokens (`web/shared/tokens.css`, `desktop/internal/uiapp/theme.go`), editorial `72ch` reading width, and a unified bottom Composer dock.
  - Enforced automated frontend size budgets (`web/app/tests/bundle-budget.test.ts`): **`74.94 KiB`** initial boot JS+CSS gzip payload (within the `< 75 KiB` budget ceiling), `< 115 KiB` total static gzip, `< 12 KiB` lazy `zh-CN.js` split, and `<= 750 LOC` max static module ceiling.
- **Paced Semantic Streaming, Smart Sticky Scroll, 3-Mode Thinking/Tool Timeline & Standalone Artifact Preview Drawer**:
  - Implemented frame-paced `requestAnimationFrame` incremental Markdown streaming in Web (`views/markdown-stream.js`, `views/streaming.js`) and `markdown.Stream` (`ByWord`) in Desktop (`canvas.go`, `stream.go`) with auto-closed fenced code blocks, zero layout shift, and Smart Sticky Scroll (instant anti-hijack yield on manual upward scroll + floating Jump-to-Latest affordance).
  - Added 3-mode Thinking disclosure (`auto_collapse` / `always_hide` / `always_expand`), grouped Tool Activity Timeline (`tool_activity_group`), standalone slide-over Artifact preview drawer (`allow-scripts`-only Tier 2 sandbox), Demo streaming showcase, and `?break_ui=1` adversarial stress fixture.
- **Global `⌘K` Command Palette, De-Cluttered Left Rail, AmpCode-Grade 4-Panel Right Context Workbench (`⌘⇧\`) & 100% Bilingual Docs Portal**:
  - Added global `⌘K` / `Ctrl+K` Command Palette across Web and Desktop for instant session/unit switching, Host/Agent targeting, hot reload, Living Mitosis, context rollover, theme/locale toggles, inspector toggle, terminal drawer toggle, and Settings.
  - Streamlined the left sidebar into flat session & parallel-unit rows and consolidated the collapsible right workbench (`⌘⇧\`, persisted `inspectorVisible`) into 4 focused panels: **Pulse**, **Changes**, **Field**, and **Approvals** (plus on-demand embedded Ghostty terminal drawer on Desktop).
  - Completed **100% `zh-CN` bilingual localization** across the Overview home page and all **6 `animus.wiki` documentation subpages** (`noema`, `architecture`, `channels`, `a2a`, `security`, `releases`) with interactive **On-This-Page** right-hand TOC, zero-FOUC hydration, and upgraded `960×316` topology SVG diagrams.

#### Milestone 3: Permanent Top-Tier Aesthetic Visual Gate Upgrade (`animus-core`, `docs/architecture/UI_VISUAL_GATE.md`)
- **Fail-Closed Top-Tier Reviewer Whitelist & Reasoning-Effort Enforcement**:
  - Upgraded [`crates/animus-core/src/self_improve/ui_visual_gate.rs`](crates/animus-core/src/self_improve/ui_visual_gate.rs) and [`docs/architecture/UI_VISUAL_GATE.md`](docs/architecture/UI_VISUAL_GATE.md) with v2 bilingual (`zh-CN`/`en`), `?break_ui=1`, and bundle-budget assertions plus strict fail-closed reviewer model and reasoning-tier validation.
  - Permanently forbids **`Gemini 4 Hydrogen (HY)`**, retired `DeepSeek V4.1 Flash`, and all fast/low-tier models (`flash` / `lite` / `mini` / `haiku`) from signing off on UI/UX visual & aesthetic reviews; mandates top-tier frontier reviewers only (**`Gemini 4 Neon (xhigh)`** or **`Gemini 4 Carbon (high)`**, with optional **`Claude Opus 5.5 (medium)`** cross-sign-off strictly capped at `medium`—rejecting `high`/`xhigh` fail-closed).
  - Verified Animus v0.3.0 Web App & `animus.wiki` documentation portal across **3 independent rounds of `Gemini 4 Carbon (High)` review covering 89 2x Retina screenshots** (`1440×900` / `1024×768` / `390×844` × `dark`/`light` × `zh-CN`/`en` × interactive & `?break_ui=1`), achieving final **`APPROVED — P0: 0, P1: 0`** sign-off.

### Fixed
- **Unix `SIGTERM` Graceful Daemon & OS-Subprocess Shutdown (`animus-daemon`)**: Added `tokio::signal::unix::SignalKind::terminate()` handling alongside `SIGINT` in `run_daemon_cli_args`, ensuring `systemd`/`launchd`/`SIGTERM` cleanly reaps all spawned NOEMA OS child subprocesses (`state.noema.shutdown_all()`), shuts down the ACP warm pool, and removes `0600` UDS socket and `daemon.token` files with zero zombie or orphaned processes.
- **Flagship Web & Docs Visual Polish (`web/app`, `web/docs`)**: Fixed preference reload race conditions (persisting local timestamps so explicit theme/locale choices never revert on reload), channel-first host selector formatting, Settings search bar alignment, mobile Markdown table overflow wrapping (`.md-table-wrap`), Composer dock and mobile Jump-to-Latest positioning, and responsive navigation clipping across `390×844` viewports.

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
