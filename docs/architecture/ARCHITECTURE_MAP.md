# Animus Architecture Map

> Single-source architectural blueprint governing module boundaries, dependency direction, state ownership, and cross-language wire contracts across the Animus monorepo.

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
| **Protocol & Contracts** | `crates/animus-protocol/`, `contracts/golden/` | Rust + static JSON fixtures | Pure wire DTOs, dual-channel specs, GenUI/A2A/Hook schemas, stateless security primitives, cross-language golden vectors |
| **Core Runtime Engines** | `crates/animus-core/`, `crates/animus-acp/` | Rust | Authoritative disk-backed engines (Profile/Config, 4-track Context, CAS GeneStore, Evolution, Varlock SecretProxy, Data-Plane MCP, Memory, DAG) & isolated `agy acp` process pool |
| **Local Daemon & Clients** | `crates/animus-daemon/`, `crates/animus-cli/`, `crates/animus-hook/` | Rust | Persistent channel-isolated daemon (`0600` UDS + HTTP/2 SSE + Control-Plane MCP + A2A v1.0.1 + Outbound Relay), operator CLI, `<2ms` synchronous hook thin client |
| **Native GPU Desktop** | `desktop/` | Go (`CGO_ENABLED=0`, MyGo v0.9.1) | Native macOS/Linux GPU shell, Tier 1 GPU cards, untrusted `widget://` Tier 2 micro-apps, channel-locked updater |
| **Cloudflare Relay & Docs** | `web/app/`, `web/docs/`, `web/shared/` | TypeScript (`workerd`) + Zero-Bundler ESM | Multi-harness A2A v1.0.1 Relay Hub (`RegistryDO`, `HarnessSessionDO`), Web Console SPA, documentation site |
| **Governance & CI** | `scripts/`, `.github/workflows/`, `.githooks/` | Bash / Node 22 / Python 3 | Privacy gate, architecture gate (`arch-check.sh`), channel-locked deployment & installers |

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
Layer 2 — Runtime Applications & Binaries
    ┌──────────────────┐  ┌────────────────────┐       ┌──────────────────┐
    │    animus-cli    │  │   animus-daemon    │       │   animus-hook    │
    │ (core+protocol)  │  │ (core+acp+protocol)│       │ (protocol ONLY;  │
    └──────────────────┘  └────────────────────┘       │  <2ms, 0 tokio)  │
                                                       └──────────────────┘
```

#### Allowed & Forbidden Rust Crate Edges

| Crate | Allowed Internal `[dependencies]` | Explicitly Forbidden Edges |
|---|---|---|
| `animus-protocol` | *(none)* | Any internal crate; any `tokio`, `axum`, `reqwest`, `hyper`, `rustls`, `openssl`, `ed25519-dalek` in `[dependencies]` |
| `animus-core` | `animus-protocol` | `animus-acp`, `animus-daemon`, `animus-cli`, `animus-hook` |
| `animus-acp` | `animus-protocol` | `animus-core`, `animus-daemon`, `animus-cli`, `animus-hook` |
| `animus-hook` | `animus-protocol` | `animus-core`, `animus-acp`, `animus-daemon`, `animus-cli`; any async runtime (`tokio`), HTTP/TLS stack (`reqwest`, `hyper`, `axum`, `rustls`, `openssl`), or `ed25519-dalek` |
| `animus-cli` | `animus-protocol`, `animus-core` | `animus-daemon`, `animus-hook` |
| `animus-daemon` | `animus-protocol`, `animus-core`, `animus-acp` | **`animus-hook` in `[dependencies]`** (inverted server -> CLI client edge); raw relative `path = "../..."` bypassing `[workspace.dependencies]` |

### 2.2 Desktop Go Package DAG (`desktop/`)

```text
assets (embed) ──────────────────────────────────────────────────────────┐
                                                                         ▼
internal/channel (stdlib only) ──┬──► internal/protocol ──┬──► internal/daemon ───┐  cmd/animus-desktop
                                 │                        ├──► internal/widget ───┼──► internal/uiapp ──►┘
                                 ├──► internal/updater ───┴───────────────────────┘
                                 └───────────────────────────────────────────────────────────────────────►┘
```

#### Allowed & Forbidden Desktop Go Edges

| Package | Allowed Internal Imports | Forbidden Rules |
|---|---|---|
| `internal/channel` | *(stdlib only)* | Any other `internal/*` package; `import "C"` |
| `internal/protocol` | `internal/channel` | `daemon`, `widget`, `updater`, `uiapp`, `mygo` |
| `internal/updater` | `internal/channel` | `daemon`, `widget`, `uiapp`, `protocol` |
| `internal/widget` | `internal/protocol` | `daemon`, `updater`, `uiapp` |
| `internal/daemon` | `internal/channel`, `internal/protocol` | `widget`, `updater`, `uiapp` |
| `internal/uiapp` | `internal/channel`, `internal/protocol`, `internal/daemon`, `internal/updater`, `internal/widget` | Storing `ui.Element`/`*ui.Context` in structs; spawning `go func()` inside pure view files (`tokens`, `components`, `cards`, `chrome`, `inspector`); calling `ui.Hex()` outside `tokens.go` |
| Entire `desktop/` | Pure Go (`CGO_ENABLED=0`) | `import "C"` or `// #cgo` anywhere |

### 2.3 Web & Cloudflare Layer DAG (`web/`)

```text
contracts/golden/ (verified by tests)
        │
web/shared/ (tokens.css, favicon.svg, theme.js, genui-policy.js)
        │ (copied at build time; zero bundler, zero external CDN)
        ├──► web/docs/ (static site -> animus.wiki)
        └──► web/app/
               ├── src/shared/ (a2a.ts, genui.ts)        [pure wire types & validators]
               ├── src/worker/security/ (env, crypto, access, ssrf, headers, logger)
               ├── src/worker/http.ts & routes/{a2a,api,well-known}.ts
               ├── src/worker/do/{registry/, session/}   [Durable Objects + SQLite]
               └── public/ (store, api, ws, genui, views/*, demo-fixtures, app.js)
```

---

## 3. State Ownership Map

Every piece of persistent or mutable runtime state has **one canonical owner**. Other components act strictly as hot caches, projections, or read-only views.

### 3.1 Out-of-Repo Local Runtime State (`$ANIMUS_PROFILE_DIR`)

All personal runtime files live strictly outside the repository (`~/.animus/` for `stable`, `~/.animus-dev/` for `dev`; permissions `0700` dirs / `0600` private files):

| State Artifact | Disk Location | Canonical Disk Owner | Hot Cache / Projection | Read-Only / Consumers |
|---|---|---|---|---|
| **Profile Config & Backups** | `<profile>/config.toml`, `<profile>/backups/config-*.toml` | `animus-core::profile` | `animus-daemon` loaded `ProfileConfig` | `animus-cli`, `animus-hook` (via `ChannelSpec`), Desktop |
| **Device Identity Key** | `<profile>/keys/relay-ed25519.key` (`0600`) | `animus-daemon::crypto` (using `animus-core::profile` atomic `0600` writer) | In-memory `DeviceIdentity` | Relay Hub (`pub_key` only), Peer Harnesses |
| **Secret Vault** | `<profile>/secrets/vault.toml` (`0600`) | `animus-core::secret_proxy::SecretStore` | None (resolved on boundary signing only; never logged) | `animus-core::secret_proxy::VarlockProxy` (blocked in `PostToolUse` hook) |
| **Working Context** | `<workspace>/.animus/working_context.md` | `animus-core::context::WorkingContext` | `animus-daemon` session handoff | ACP sessions after `context_rollover`, `animus-cli` |
| **Out-of-Band Trace & Journal** | `<profile>/traces/<sid>/{blobs,requests}.jsonl`, `<profile>/traces/journal.jsonl` | `animus-core::context::{OutOfBandTraceStore, HumanJournal}` | `animus-daemon` bounded session ring buffer | `animus-cli context inspect`, slow-loop reflection |
| **CAS Gene Store** | `<profile>/cas/` | `animus-core::gene_store::GeneStore` | Compiled always-on prompt (`<= 3 KB`) | `animus-cli rollback`, `animus-daemon` |
| **Evolution & Revert Telemetry** | `<profile>/evolution/{proposals,telemetry,IMPOSSIBLE.md}` | `animus-core::evolution::EvolutionEngine` | `animus-daemon` live approval challenge index & `HarnessHealth.revert_rate` | `animus-cli evolve`, Desktop/Web Inspector |
| **Tier 2 UI Artifacts** | `<profile>/artifacts/<ui_id>.{html,json,meta.json}` (`0600`) | `animus-daemon::state::ArtifactStore` (using atomic `0600` writes) | None (model trajectories receive ONLY `UiArtifactRef`) | Desktop `widget://`, Web SPA iframe, `GET /api/v1/artifacts/{id}` |
| **Desktop Last-Good State** | `<profile>/state/desktop_last_good.json` | `desktop/internal/updater` | None | `desktop` rollback check |

### 3.2 In-Memory & Concurrency Ownership Boundaries

| Component | Mutable State | Exclusive Owner | Synchronization Contract |
|---|---|---|---|
| **`animus-daemon`** | Bounded `sessions`, `approvals`, `consumed_nonces`, `a2a_tasks`, `mcp_sessions` | `DaemonState` (backed by `animus-core` persistence handles) | `tokio::sync::RwLock`; signature/expiry verified **before** nonce insertion; bounded capacity/TTL |
| **`desktop/internal/uiapp`** | `*Studio` UI state, `CardRenderState` | MyGo main UI thread **exclusively** | Background goroutines NEVER read/write `*Studio` fields directly; mutations dispatched via `RunOnUI` (`win.Update`); `appCtx` cancels all tasks on `Close()` |
| **`desktop/internal/daemon`** | `Client` transport mode, base URL, HTTP/SSE clients | `daemon.Client` | `sync.RWMutex` protects mode & spec; single authoritative `client.Mode()` (no mirrored `s.connMode` copy) |
| **`desktop/internal/widget`** | Registered Tier 2 entries & WebViews | `widget.Host` | `sync.RWMutex`; replacing an existing `entry.ID` destroys the superseded `*mygo.WebView` and removes stale `byPage` mapping |
| **`RegistryDO` (Cloudflare)** | `harnesses`, `enrollment_tokens`, `acl_rules`, `replay_jtis`, `ws_tickets`, `audit_logs` | Single-threaded DO SQLite | Periodic expiration cleanup on all ephemeral tables (`ws_tickets`, `replay_jtis`, `enrollment_tokens`); indexed `audit_logs(ts)` |
| **`HarnessSessionDO` (Cloudflare)** | `approvals`, `stream_buffer`, `inflight_calls`, `active_epoch` | Single-threaded DO SQLite | `active_epoch` persisted before closing superseded WS; periodic `alarm()` sweeps expired `stream_buffer` & `inflight_calls` |
| **Web SPA (`web/app/public/`)** | Client view store, active stream | Single-threaded browser module (`store.js`) | Append-only chat DOM updates (never destroy existing Tier 2 iframes); single delegated `window.message` listener via `Map<HTMLIFrameElement, cb>` |

---

## 4. Cross-Language Wire Protocol SSOT Manifest

All cross-language wire contracts are rooted in `crates/animus-protocol` and locked by deterministic JSON fixtures in `contracts/golden/`. Any wire schema change MUST update `crates/animus-protocol` and regenerate/update `contracts/golden/` first (`ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts`).

| Golden Fixture | Authoritative Rust Source | Locked Scope | Consumers (Verified in CI) |
|---|---|---|---|
| `contracts/golden/channel-specs.json` | `crates/animus-protocol/src/channel.rs` | `dev` / `stable` 8-dimension isolation table (profile dir, config, gemini dir, app-data-dir, UDS/MCP sockets, HTTP port/bind, macOS bundle/app, systemd/launchd, daemon binary), cross-channel rejection cases, invalid channel inputs | Rust `animus-protocol`, Go `desktop/internal/channel`, `desktop/mygo.config.ts`, `scripts/{arch-check,dev-ctyun,install-stable-macos}.sh` |
| `contracts/golden/genui-cards.json` | `crates/animus-protocol/src/genui.rs` | All 7 `CardBlock` variants (`CardSchema`), 3 `GenUiMode` modes, `UiArtifactRef`, `MAX_TIER2_HTML_BYTES` (256 KiB), `TIER2_FORBIDDEN_PATTERNS`, `TIER2_IFRAME_SANDBOX`, `TIER2_SRCDOC_CSP`, positive & negative Tier 2 vectors | Rust `animus-protocol`, Go `desktop/internal/protocol`, TS `web/app/src/shared/genui.ts`, JS `web/shared/genui-policy.js` |
| `contracts/golden/a2a-v1.json` | `crates/animus-protocol/src/a2a.rs` | A2A v1.0.1 constants (`A2A-Version: 1.0`, 11 PascalCase methods, 16 error codes, 3 Extension URIs + relay binding, 5 media types incl. `MEDIA_TYPE_APPROVAL_DECISION`), `AgentCard`, `SendMessage` req/resp, 4 flat `Part` variants (zero `kind`), 4 `StreamResponse` variants, 9 `TASK_STATE_*`, 3 `ROLE_*`, `ApprovalChallenge` | Rust `animus-protocol` & `animus-daemon`, Go `desktop/internal/protocol`, TS `web/app/src/shared/a2a.ts` |
| `contracts/golden/daemon-api.json` | `crates/animus-protocol/src/daemon_api.rs`, `harness.rs` | `HealthResponse`, `OpsStatusResponse`, `RolloverRequest`/`Response`, `ApprovalDecideRequest`, `WidgetActionRequest` (`actionId`, `payload`) & `WidgetActionResponse`, all 12 `DaemonStreamEvent` variants | Rust `animus-protocol` & `animus-daemon`, Go `desktop/internal/daemon` & `internal/protocol`, TS `web/app` |
| `contracts/golden/approval-attestation-vector.json` | `crates/animus-protocol/src/security.rs`, `a2a.rs` | `TEST_VECTOR_ONLY` Ed25519 keypair, fixed `.000Z` RFC 3339 `HubApprovalAttestationPayload`, RFC 8785 JCS canonical string, `animus-approval-attestation-v1\n` domain-separated transcript, deterministic Ed25519 signature, JCS edge cases | Rust `animus-protocol` & `animus-daemon`, Go `desktop/internal/protocol`, TS `web/app/src/worker/security/crypto.ts` |

### Product Version SSOT

- Canonical version source: root `Cargo.toml` `[workspace.package].version` (exposed in Rust as `animus_protocol::ANIMUS_VERSION`).
- All manifests (`web/app/package.json`, `web/docs/package.json`, `desktop/mygo.config.ts`, `desktop/cmd/animus-desktop/main.go` default, docs install snippets) must match `[workspace.package].version`, enforced by `scripts/arch-check.sh` and `.github/workflows/release.yml`.

---

## 5. Architecture Decision Records (ADRs)

- [ADR-001: Protocol SSOT and Cross-Language Golden Contracts](ADR-001-protocol-ssot-and-golden-contracts.md)
- [ADR-002: Rust Core Canonical Ownership and Zero-Async Hook Boundary](ADR-002-rust-core-canonical-ownership.md)
- [ADR-003: Deep Modules for Desktop GPU UI and Cloudflare Web Platform](ADR-003-deep-modules-desktop-and-web.md)
- [ADR-004: Fail-Closed Security Invariants and Enforceable CI Architecture Gates](ADR-004-fail-closed-security-and-enforceable-ci.md)
