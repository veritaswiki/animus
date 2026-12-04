# Animus Architecture Map

> Single-source architectural blueprint governing module boundaries, dependency direction, state ownership, cross-language wire contracts, and machine-enforced CI architecture gates across the Animus monorepo.

## 1. System Topology Overview

Animus is a multi-language, out-of-repo profile agent runtime composed of four subsystems anchored on a shared wire-contract layer:

```text
                        ┌──────────────────────────────────────────────┐
                        │  contracts/golden/ (Cross-Language SSOT)     │
                        │  channel-specs · genui-cards · a2a-v1        │
                        │  daemon-api · approval-attestation-vector    │
                        └──────┬───────────────┬───────────────┬───────┘
                               │               │               │
                 ┌─────────────▼───┐   ┌───────▼────────┐   ┌──▼──────────────────┐
                 │  Rust Workspace │   │ MyGo Desktop   │   │ Cloudflare Web/Hub  │
                 │  (crates/)      │   │ (desktop/)     │   │ (web/app, web/docs) │
                 └─────────────────┘   └────────────────┘   └─────────────────────┘
```

| Subsystem | Location | Language / Runtime | Primary Role |
|---|---|---|---|
| **Protocol & Contracts** | `crates/animus-protocol/`, `contracts/golden/`, `contracts/openapi/`, `contracts/schemas/` | Rust + OpenAPI 3.1 + JSON Schema | Pure wire DTOs, dual-channel specs, GenUI/A2A/Hook/Mesh/AI-Memory/Self-Improve & **Animus Polycentric Field** (Animus Sovereign Cipher `noema-cipher/v1`, Living Mitosis) schemas & evaluators, stateless security primitives, 7 cross-language golden vectors |
| **Core Runtime Engines** | `crates/animus-core/`, `crates/animus-acp/` | Rust | Unified `CoreRuntime` disk-backed engines (Profile/Config, 4-track Context, CAS GeneStore, Evolution, 4-Layer AI Cognitive Memory Fabric, Autonomous `SelfImproveOrchestrator` + fail-closed `ui_visual_gate`, **Animus Sovereign Cipher** `noema-cipher/v1` handshake/double-ratchet/offline lineage/encrypted checkpoints, Varlock SecretProxy, Data-Plane MCP, DAG) & multi-ACP process pool (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`) |
| **Local Daemon & Clients** | `crates/animus-daemon/`, `crates/animus-cli/`, `crates/animus-hook/` | Rust | Route A Multicall single binary (`animus` + `animus-daemon -> animus` symlink + `animus daemon ...`) embedding persistent daemon (`0600` UDS `peer_cred` + per-boot Bearer token + DNS-rebinding/CSRF guards + **Animus Polycentric Field** multi-locus supervisor & Living Mitosis hot-upgrade on `/api/v1/field/*` & `/api/v1/noema/*` + Multi-ACP Mesh + Zero-Restart Hot-Reload + A2A v1.0.1 + Relay-Blind Outbound Relay) plus standalone `<2ms` zero-async `animus-hook` (`X-Animus-Noema-Locus`) |
| **Native GPU Desktop** | `desktop/` | Go (`CGO_ENABLED=0`, MyGo v0.9.1) | Native macOS/Linux GPU shell, **Animus Field** & Living Mitosis Workbench, Multi-ACP Mesh Workbench, AI Memory Dashboard, Self-PR Evidence Center, Tier 1 GPU cards, untrusted `widget://` Tier 2 micro-apps, Route A channel-locked updater |
| **Cloudflare Relay & Docs** | `web/app/`, `web/docs/`, `web/shared/` | TypeScript (`workerd`) + Zero-Bundler ESM | Multi-harness A2A v1.0.1 + Mesh + Relay-Blind **Animus Sovereign Cipher** Hub (`RegistryDO`, `HarnessSessionDO` + `do/{registry,session}/*`), modular Web Mesh & **Animus Field** Console SPA with Self-PR 4-layer gate cards, documentation site |
| **Governance & CI** | `scripts/`, `.github/workflows/`, `.githooks/` | Bash / Node 22 / Python 3 | Privacy gate (`privacy-scan.sh`), 11-gate architecture & safety enforcer (`arch-check.sh`), permanent [UI/UX Visual Audit Gate](UI_VISUAL_GATE.md), SHA-pinned supply-chain workflows, Route A `zstd -19` + CycloneDX SBOM releases |

---

## 2. Strict Unidirectional Dependency DAGs

### 2.1 Rust Workspace Crate DAG (`crates/`)

```text
Layer 0 — Pure Contracts & Stateless Policies (zero internal deps, zero async/HTTP/TLS)
    ┌──────────────────┐
    │ animus-protocol  │  (chrono, serde, serde_json, sha2, thiserror, toml)
    └────────┬─────────┘
             │
             ├──────────────────────────┬──────────────────────────┐
             ▼                          ▼                          ▼
Layer 1 — Canonical Core Engines & Adapters (depend ONLY on Layer 0)
    ┌──────────────────┐       ┌──────────────────┐                │
    │   animus-core    │       │    animus-acp    │                │
    └────────┬─────────┘       └────────┬─────────┘                │
             │                          │                          │
             ├─────────────┬────────────┘                          │
             ▼             ▼                                       ▼
Layer 2 — Runtime Applications & Binaries (Route A Multicall + Standalone <2ms Hook)
    ┌────────────────────┐                             ┌──────────────────┐
    │   animus-daemon    │ (core+acp+protocol)         │   animus-hook    │
    └─────────┬──────────┘                             │ (protocol ONLY;  │
              ▼                                        │  <2ms, 0 tokio)  │
    ┌────────────────────┐                             └──────────────────┘
    │     animus-cli     │ (multicall `animus` + symlink `animus-daemon`)
    │(core+daemon+proto) │
    └────────────────────┘
```

#### Allowed & Forbidden Rust Crate Edges (Enforced by `scripts/arch-check.sh` Gate 1)

| Crate | Allowed Internal `[dependencies]` | Explicitly Forbidden Edges |
|---|---|---|
| `animus-protocol` | *(none)* | Any internal crate; any `tokio`, `axum`, `reqwest`, `hyper`, `rustls`, `openssl`, `ed25519-dalek` in `[dependencies]` |
| `animus-core` | `animus-protocol` | `animus-acp`, `animus-daemon`, `animus-cli`, `animus-hook` |
| `animus-acp` | `animus-protocol` (optional `animus-core`) | `animus-daemon`, `animus-cli`, `animus-hook` |
| `animus-hook` | `animus-protocol` | `animus-core`, `animus-acp`, `animus-daemon`, `animus-cli`; any transitive `tokio`, `axum`, `reqwest`, `hyper`, `rustls`, `openssl`, `ed25519` |
| `animus-cli` | `animus-protocol`, `animus-core`, `animus-daemon` | `animus-hook` (Route A Multicall merges CLI + Daemon while keeping `animus-hook` strictly isolated) |
| `animus-daemon` | `animus-protocol`, `animus-core`, `animus-acp` | **`animus-hook` or `animus-cli` in `[dependencies]`** (zero inverted edges, zero cycles); raw relative `path = "../..."` bypassing `[workspace.dependencies]` |

### 2.2 Desktop Go Package DAG (`desktop/`)

```text
assets (embed) ──────────────────────────────────────────────────────────┐
                                                                         ▼
internal/channel (stdlib only) ──┬──► internal/protocol ──┬──► internal/daemon ───┐  cmd/animus-desktop
                                 │                        ├──► internal/widget ───┼──► internal/uiapp ──►┘
                                 ├──► internal/updater ───┴───────────────────────┘
                                 └───────────────────────────────────────────────────────────────────────►┘
```

#### Allowed & Forbidden Desktop Go Edges (Enforced by `scripts/arch-check.sh` Gate 4)

| Package | Allowed Internal Imports | Forbidden Rules |
|---|---|---|
| `internal/channel` | *(stdlib only)* | Any other `internal/*` package; `import "C"` |
| `internal/protocol` | `internal/channel` | `daemon`, `widget`, `updater`, `uiapp`, `mygo` |
| `internal/updater` | `internal/channel` | `daemon`, `widget`, `uiapp`, `protocol` |
| `internal/widget` | `internal/protocol` | `daemon`, `updater`, `uiapp` |
| `internal/daemon` | `internal/channel`, `internal/protocol` | `widget`, `updater`, `uiapp` |
| `internal/uiapp` | `internal/channel`, `internal/protocol`, `internal/daemon`, `internal/updater`, `internal/widget` | Storing `ui.Element`/`*ui.Context` in structs; spawning `go func()` inside pure view files (`rail.go`, `canvas.go`, `cards.go`, `components.go`, `inspector.go`, `theme.go`); calling `ui.Hex()` outside `theme.go`; static `"fence-card"` key |
| Entire `desktop/` | Pure Go (`CGO_ENABLED=0`) | `import "C"` or `// #cgo` anywhere |

### 2.3 Web & Cloudflare Layer DAG (`web/`)

```text
contracts/golden/ (verified by web/app/tests/golden-contracts.test.ts)
        │
web/shared/ (tokens.css, favicon.svg, theme.js, genui-policy.js, genui-policy.d.ts)
        │ (copied at build time; zero bundler, zero external CDN)
        ├──► web/docs/ (static site -> animus.wiki; pages.mjs reads Cargo.toml version)
        └──► web/app/
               ├── src/shared/ (a2a.ts, genui.ts)                        [pure wire types & validators]
               ├── src/worker/security/ (env, crypto, access, ssrf, headers, logger)
               ├── src/worker/lib/ (http.ts, a2a-validation.ts)
               ├── src/worker/routes/ (a2a.ts, console.ts, health.ts, relay.ts)
               ├── src/worker/do/
               │     ├── registry-do.ts + registry/{store,enrollment,acl,tickets}.ts
               │     └── harness-session-do.ts + session/{store,handshake,approval,relay-bridge}.ts
               └── public/ (store, api, genui, demo-fixtures, views/{chat,fleet,inspector}, app.js)
```

---

## 3. Converged Module Tree & Production Line-Count Baseline

> Counts below reflect non-test production lines (excluding Rust `#[cfg(test)]` blocks, Go `*_test.go`, and `tests/`). All 118 production files are verified against `scripts/arch-check.sh` Gate 8 (default ceiling **750 LOC**; 113/118 files are `<= 631` LOC, and 5 pre-existing core/schema files are locked under a strictly non-growing monotonic ratchet).

### 3.1 Major Decompositions Completed (Before -> After)

| Former Monolith | Pre-Refactor LOC | Converged Modules & Production LOC |
|---|---:|---|
| `crates/animus-daemon/src/a2a_server.rs` | 1,982 | `a2a/{tasks.rs (525), http.rs (502), approvals.rs (289), rpc.rs (243), mod.rs (188), card.rs (187)}` |
| `crates/animus-daemon/src/state.rs` | 1,032 | `state/{approvals.rs (355), sessions.rs (318), mod.rs (288), artifacts.rs (132)}` (removed from Gate 8 ratchet) |
| `crates/animus-cli/src/main.rs` | 1,195 | `main.rs (121)` + `cmd/{doctor (327), mcp (240), context (228), evolve (174), rollback (41), channel (38), profile (35), mod (9)}` |
| `crates/animus-hook/src/lib.rs` | 653+ | `lib.rs (185)` + `main.rs (98)` (all DTOs, evaluators & out-of-repo symlink guard unified into `animus-protocol`) |
| `desktop/internal/uiapp/studio.go` | 1,546 | `studio.go (281)` + `{inspector (427), actions (402), cards (387), stream (335), showcase (315), canvas (293), state (271), card_state (261), theme (229), components (194), rail (120)}` |
| `web/app/src/worker/index.ts` | 1,179 | `index.ts (98)` + `lib/{a2a-validation (267), http (176)}` + `routes/{a2a (453), console (389), health (67), relay (27)}` |
| `web/app/src/worker/do/harness-session-do.ts` | 1,340 | `harness-session-do.ts (373)` + `do/session/{relay-bridge (515), store (331), approval (318), handshake (235)}` |
| `web/app/src/worker/do/registry-do.ts` | 769 | `registry-do.ts (189)` + `do/registry/{store (238), enrollment (228), acl (219), tickets (95)}` |
| `web/app/public/app.js` | 1,019 | `app.js (384)` + `{genui (354), demo-fixtures (231), views/chat (198), api (184), views/inspector (150), views/fleet (140), store (39)}` |

### 3.2 Subsystem Production Inventory

| Subsystem | Files | Prod LOC | Largest File | Ratcheted Files (`> 750` LOC) |
|---|---:|---:|---|---:|
| `crates/animus-protocol/src/` | 10 | 3,383 | `a2a.rs` (908) | 1 (`a2a.rs` <= 908) |
| `crates/animus-core/src/` | 11 | 5,763 | `context.rs` (892) | 3 (`context.rs` <= 892, `gene_store.rs` <= 785, `evolution.rs` <= 772) |
| `crates/animus-acp/src/` | 8 | 2,398 | `transport.rs` (504) | 0 |
| `crates/animus-daemon/src/` | 20 | 6,236 | `relay.rs` (631) | 0 |
| `crates/animus-cli/src/` | 9 | 1,213 | `cmd/doctor.rs` (327) | 0 |
| `crates/animus-hook/src/` | 2 | 283 | `lib.rs` (185) | 0 |
| `desktop/` (`*.go` non-test) | 23 | 6,377 | `internal/daemon/client.go` (586) | 0 |
| `web/app/src/` (`*.ts`) | 27 | 6,497 | `shared/a2a.ts` (764) | 1 (`shared/a2a.ts` <= 764) |
| `web/app/public/` (`*.js`) | 8 | 1,680 | `app.js` (384) | 0 |
| `web/shared/` + `web/docs/src/` | 5 | 864 | `web/docs/src/pages.mjs` (592) | 0 |

---

## 4. State Ownership Map

Every piece of persistent or mutable runtime state has **one canonical owner**. Other components act strictly as hot caches, projections, or read-only views.

### 4.1 Out-of-Repo Local Runtime State (`$ANIMUS_PROFILE_DIR`)

All personal runtime files live strictly outside the repository (`~/.animus/` for `stable`, `~/.animus-dev/` for `dev`; permissions `0700` dirs / `0600` private files):

| State Artifact | Disk Location | Canonical Disk Owner | Hot Cache / Projection | Read-Only / Consumers |
|---|---|---|---|---|
| **Profile Config & Backups** | `<profile>/config.toml`, `<profile>/backups/config-*.toml` | `animus-core::profile` (`CoreRuntime`) | `animus-daemon` loaded `ProfileConfig` | `animus-cli`, `animus-hook` (via `ChannelSpec`), Desktop |
| **Device Identity Key** | `<profile>/keys/relay-ed25519.key` (`0600`) | `animus-daemon::crypto` (via `animus-core::fs_util` atomic `0600` writer) | In-memory `DeviceIdentity` | Relay Hub (`pub_key` only), Peer Harnesses |
| **Secret Vault** | `<profile>/secrets/vault.toml` (`0600`) | `animus-core::secret_proxy::SecretStore` | None (resolved on boundary signing only; never logged) | `animus-core::secret_proxy::VarlockProxy` (blocked in `PostToolUse` hook) |
| **Working Context** | `<workspace>/.animus/working_context.md` | `animus-core::context::WorkingContext` | `animus-daemon` session handoff (`rollover_session`) | ACP sessions after `context_rollover`, `animus-cli` |
| **Out-of-Band Trace & Journal** | `<profile>/traces/trace/<sid>/{blobs,requests,journal.jsonl}` (`0600`) | `animus-core::context::{OutOfBandTraceStore, HumanJournal}` | `animus-daemon` bounded session ring buffer | `animus-cli context inspect`, slow-loop reflection |
| **CAS Gene Store** | `<profile>/cas/` | `animus-core::gene_store::GeneStore` | Compiled always-on prompt (`<= 3 KB`) | `animus-cli rollback`, `animus-daemon` |
| **Evolution & Revert Telemetry** | `<profile>/evolution/{proposals,telemetry,IMPOSSIBLE.md}` | `animus-core::evolution::EvolutionEngine` | `animus-daemon` live approval challenge index & `HarnessHealth.revert_rate` | `animus-cli evolve`, Desktop/Web Inspector |
| **Tier 2 UI Artifacts** | `<profile>/artifacts/<ui_id>.{html,json,meta.json}` (`0600`) | `animus-daemon::state::ArtifactStore` (atomic `0600` writes) | None (model trajectories receive ONLY `UiArtifactRef`) | Desktop `widget://`, Web SPA iframe, `GET /api/v1/artifacts/{id}` |
| **Desktop Last-Good State** | `<profile>/state/desktop_last_good.json` | `desktop/internal/updater` | None | `desktop` rollback check |

### 4.2 In-Memory & Concurrency Ownership Boundaries

| Component | Mutable State | Exclusive Owner | Synchronization Contract |
|---|---|---|---|
| **`animus-daemon`** | Bounded `sessions`, `approvals`, `consumed_nonces`, `a2a_tasks`, `mcp_sessions` | `DaemonState` (backed by `CoreRuntime` persistence handles) | `tokio::sync::RwLock`; signature/expiry verified **before** nonce insertion; bounded capacity/TTL |
| **`desktop/internal/uiapp`** | `*Studio` UI state, `CardRenderState` | MyGo main UI thread **exclusively** | Background goroutines NEVER read/write `*Studio` fields directly; mutations dispatched via `RunOnUI` (`win.Update`); `appCtx` cancels all tasks on `Close()` |
| **`desktop/internal/daemon`** | `Client` transport mode, base URL, HTTP/SSE clients | `daemon.Client` | `sync.RWMutex` protects mode & spec; single authoritative `client.Mode()` (no mirrored `s.connMode` copy) |
| **`desktop/internal/widget`** | Registered Tier 2 entries & WebViews | `widget.Host` | `sync.RWMutex`; replacing an existing `entry.ID` destroys the superseded `*mygo.WebView` and removes stale `byPage` mapping |
| **`RegistryDO` (Cloudflare)** | `harnesses`, `enrollment_tokens`, `acl_rules`, `replay_jtis`, `ws_tickets`, `audit_logs` | Single-threaded DO SQLite | Periodic expiration cleanup on all ephemeral tables (`ws_tickets`, `replay_jtis`, `enrollment_tokens`); indexed `audit_logs(ts)` |
| **`HarnessSessionDO` (Cloudflare)** | `approvals`, `stream_buffer`, `inflight_calls`, `active_epoch` | Single-threaded DO SQLite | `active_epoch` persisted before closing superseded WS; periodic `alarm()` sweeps expired `stream_buffer` & `inflight_calls` |
| **Web SPA (`web/app/public/`)** | Client view store, active stream | Single-threaded browser module (`store.js`) | Append-only chat DOM updates (never destroy existing Tier 2 iframes); single delegated `window.message` listener via `Map<HTMLIFrameElement, cb>` |

---

## 5. Cross-Language Wire Protocol SSOT & Enforceable CI Gates

### 5.1 Golden Contract Fixtures (`contracts/golden/`)

All cross-language wire contracts are rooted in `crates/animus-protocol` and locked by deterministic JSON fixtures in `contracts/golden/`. Any wire schema change MUST update `crates/animus-protocol` and regenerate/update `contracts/golden/` first (`ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts`).

| Golden Fixture | Authoritative Rust Source | Locked Scope | Consumers (Verified in CI) |
|---|---|---|---|
| `contracts/golden/channel-specs.json` | `crates/animus-protocol/src/channel.rs` | `dev` / `stable` 8-dimension isolation table, cross-channel rejection cases, invalid channel inputs | Rust `animus-protocol`, Go `desktop/internal/channel`, `desktop/mygo.config.ts`, `scripts/{arch-check,dev-ctyun,install-stable-macos}.sh` |
| `contracts/golden/genui-cards.json` | `crates/animus-protocol/src/genui.rs` | All 7 `CardBlock` variants (`CardSchema`), 3 `GenUiMode` modes, `UiArtifactRef`, `MAX_TIER2_HTML_BYTES` (256 KiB), `TIER2_FORBIDDEN_PATTERNS`, `TIER2_IFRAME_SANDBOX`, `TIER2_SRCDOC_CSP` | Rust `animus-protocol`, Go `desktop/internal/protocol`, TS `web/app/src/shared/genui.ts`, JS `web/shared/genui-policy.js` |
| `contracts/golden/a2a-v1.json` | `crates/animus-protocol/src/a2a.rs` | A2A v1.0.1 constants (`A2A-Version: 1.0`, 11 PascalCase methods, 16 error codes, 3 Extension URIs + relay binding, 5 media types), `AgentCard`, `SendMessage` req/resp, 4 flat `Part` variants, 4 `StreamResponse` variants, 9 `TASK_STATE_*`, `ApprovalChallenge` | Rust `animus-protocol` & `animus-daemon`, Go `desktop/internal/protocol`, TS `web/app/src/shared/a2a.ts` |
| `contracts/golden/daemon-api.json` | `crates/animus-protocol/src/daemon_api.rs`, `harness.rs` | `HealthResponse`, `OpsStatusResponse`, `RolloverRequest`/`Response`, `ApprovalDecideRequest`, `WidgetActionRequest` (`actionId`, `payload`) & `WidgetActionResponse`, all 12 `DaemonStreamEvent` variants | Rust `animus-protocol` & `animus-daemon`, Go `desktop/internal/daemon` & `internal/protocol`, TS `web/app` |
| `contracts/golden/approval-attestation-vector.json` | `crates/animus-protocol/src/security.rs`, `a2a.rs` | `TEST_VECTOR_ONLY` Ed25519 keypair, fixed `.000Z` RFC 3339 `HubApprovalAttestationPayload`, RFC 8785 JCS canonical string, `animus-approval-attestation-v1\n` domain transcript, deterministic Ed25519 signature | Rust `animus-protocol` & `animus-daemon`, Go `desktop/internal/protocol`, TS `web/app/src/worker/security/crypto.ts` |
| `contracts/golden/v02-mesh-memory-evolve.json` | `crates/animus-protocol/src/{mesh,ai_memory,self_improve}.rs` | Multi-ACP 6 providers + Antigravity `--agent` prohibition, 6 Mesh verbs, `AiMemoryFrame` budget/prefix hash, `CausalMemoryEdge`, 4-layer `SelfPrRun` gate, `HotReloadReport` | Rust `animus-protocol`, Go `desktop/internal/protocol`, TS `web/app/src/shared/mesh.ts` |
| `contracts/golden/v03-noema-field-cipher.json` | `crates/animus-protocol/src/noema{,.rs,/cipher.rs,/mitosis.rs}` | **Animus Polycentric Field** (`entitySpecies: "Animus"`) & **Animus Sovereign Cipher** (`noema-cipher/v1`) constants, 7 `LocusRole`s, 10 `MitosisStage`s, offline Ed25519 `LocusLineageCert` monotonic attenuation, mutual handshake, `NoemaSealedEnvelope` cognitive AAD canonical/SHA-256, monotonic `SovereigntyLease`, zero-downtime Living Mitosis (`PrimaryReclaimed` & `RolledBackToShadow`) | Rust `animus-protocol` & `animus-core` & `animus-daemon`, Go `desktop/internal/protocol`, TS `web/app/src/shared/noema.ts` |

### 5.2 Enforceable Architecture Gate Index (`scripts/arch-check.sh`)

Run locally (`bash scripts/arch-check.sh`, `< 1s`), in `scripts/dev-ctyun.sh check`, and as the blocking `arch-check` job in `.github/workflows/ci.yml`:

| Gate | Invariant Enforced | Exact Check Mechanism |
|---|---|---|
| **1/8 Rust Crate DAG & Hook Red Line** | Zero cycles; strict Layer 0 -> 1 -> 2 internal edges; `animus-daemon` NEVER depends on `animus-hook`; `animus-hook` transitive graph contains zero `tokio\|axum\|reqwest\|hyper\|rustls\|openssl\|ed25519` | `cargo metadata --no-deps --format-version 1` + `cargo tree -p animus-hook --edges normal --locked` |
| **2/8 Workspace Dependency Governance** | Zero hardcoded `../animus-` or `../` paths in sub-crate manifests; all `[workspace.dependencies]` entries and shared (`>= 2` crates) third-party deps use `workspace = true` | Root + `crates/*/Cargo.toml` TOML & line scanner |
| **3/8 Rust Production Hygiene** | Zero `.unwrap()`/`.expect()` in non-`#[cfg(test)]` Rust production code; zero `--agent` CLI flag construction outside explicit guard/diagnostic allowlist | Token-aware Rust `#[cfg(test)]` stripper + code scanner across `crates/*/src/**/*.rs` |
| **4/8 Desktop Go Architecture & Purity** | Zero `import "C"` / `// #cgo`; `ui.Hex(` exclusively in `theme.go`; zero `go func(` in pure view files (`rail`, `canvas`, `cards`, `components`, `inspector`, `theme`); zero static `"fence-card"` key; strict Desktop Go package DAG | Comment-preserving Go AST/line scanner across `desktop/**/*.go` |
| **5/8 Web & GenUI Security/Design** | Zero `allow-same-origin` in `web/app/` runtime code & `TIER2_IFRAME_SANDBOX`; zero inline `style=` in `web/app/public/index.html` & `web/docs/src/pages.mjs`; fail-closed `security/env.ts` delegation in `crypto.ts` & Worker (zero bare `ENVIRONMENT !== "production"`); zero `account_id`/`zone_id`/`routes`/`.cloudflareaccess.com` in tracked `wrangler.jsonc` | Comment-stripped HTML/JS/TS/JSONC scanner |
| **6/8 Golden Contract SSOT** | All 5 `contracts/golden/*.json` fixtures exist & parse as non-empty JSON; all 3 cross-language test suites (`golden_contracts.rs`, `golden_test.go`, `golden-contracts.test.ts`) exist and reference all 5 fixtures | Fixture & test manifest validator |
| **7/11 Version SSOT** | Root `Cargo.toml` `[workspace.package].version` matches `desktop/cmd/animus-desktop/main.go`, `desktop/mygo.config.ts` (stable & `-dev.N`), `web/app/package.json`, `web/docs/package.json`, and `web/app/src/shared/a2a.ts` (`ANIMUS_VERSION`) 100% | Multi-manifest version extractor |
| **8/11 Anti-God-File Ceiling & Ratchet** | Default production ceiling `<= 750` LOC across Rust (`src/**/*.rs` non-test), Go (`desktop/**/*.go` non-test), TS (`web/app/src/**/*.ts`), and JS (`web/app/public/**/*.js`); 5 pre-existing core/schema files locked to a strictly non-growing monotonic ratchet (stale entries fail once `<= 750`) | Cross-language prod line counter + ratchet table |
| **9/11 Rust Memory Safety** | Every crate & binary entrypoint declares `#![forbid(unsafe_code)]`; zero `unsafe` blocks/functions or `allow(unsafe_code)` across `crates/*/src/**/*.rs` | `cargo metadata` target root + token scanner |
| **10/11 OpenAPI 3.1 & JSON Schema Contracts** | All required JSON Schemas (`contracts/schemas/*.schema.json`), v0.2.0 golden fixture (`contracts/golden/v02-mesh-memory-evolve.json`), and `contracts/openapi/animus-daemon.openapi.yaml` validate cleanly with all required paths & schemas | Schema + OpenAPI structural validator |
| **11/11 GitHub Actions SHA Pinning** | Every external `uses:` action in `.github/workflows/*.yml` is pinned to an immutable 40-hex commit SHA (or `@sha256:` for Docker actions) | Workflow YAML pinning auditor |

### 5.3 Hardened CI Workflow Matrix (`.github/workflows/ci.yml`)

| Job | Dependencies | Enforced Checks |
|---|---|---|
| `arch-check` | *(entry gate)* | `scripts/privacy-scan.sh --all` + `scripts/arch-check.sh` (all 11 gates) |
| `rust` | `arch-check` | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` |
| `desktop-go` | `arch-check` | `go vet ./...`, `mygo vet .` (MyGo v0.9.1 + Node 22), `CGO_ENABLED=0 go test -count=1 ./...`, `go test -race -count=1 ./...`, `GOOS=darwin GOARCH=arm64 CGO_ENABLED=0 go build` |
| `web` | `arch-check` | `web/app` `npm install --no-audit --no-fund`, `web/docs` `npm run check`, `web/app` `CI=true npm run check` (strict `tsc --noEmit` across `src/` + `tests/` + `node --test`), `node scripts/deploy-cf.mjs --target all --dry-run` |

---

## 6. Architecture Decision Records & Governance Specs

- [ANIMUS_FIRST_PRINCIPLES: Animus First Principles — Polycentric Autonomous Intelligence Field, Living Mitosis & Animus Sovereign Cipher (`noema-cipher/v1`)](ANIMUS_FIRST_PRINCIPLES.md) *(supersedes historical [`NOEMA_MANIFESTO.md`](NOEMA_MANIFESTO.md))*
- [UI_VISUAL_GATE: Permanent Multi-Viewport, Dual-Theme Independent Visual Audit Gate](UI_VISUAL_GATE.md)
- [ADR-001: Protocol SSOT and Cross-Language Golden Contracts](ADR-001-protocol-ssot-and-golden-contracts.md)
- [ADR-002: Rust Core Canonical Ownership and Zero-Async Hook Boundary](ADR-002-rust-core-canonical-ownership.md)
- [ADR-003: Deep Modules for Desktop GPU UI and Cloudflare Web Platform](ADR-003-deep-modules-desktop-and-web.md)
- [ADR-004: Fail-Closed Security Invariants and Enforceable CI Architecture Gates](ADR-004-fail-closed-security-and-enforceable-ci.md)
