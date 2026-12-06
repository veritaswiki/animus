# Animus

**Self-Evolving Generative UI & Multi-Harness Agent Runtime** built with **Rust**, **GPUI Native Desktop UI**, **Web Console**, **Agent Client Protocol (ACP)**, and **Google A2A**.

- **Docs & Releases**: `https://animus.wiki`
- **Multi-Harness Relay & Web Console**: `https://app.animus.wiki`
- **License**: Dual-licensed under [`MIT`](LICENSE-MIT) OR [`Apache-2.0`](LICENSE-APACHE)

---

## Architectural Highlights

1. **Animus Polycentric Field, Living Mitosis & Animus Sovereign Cipher (`noema-cipher/v1`)**
   - First-principles polycentric intelligence architecture ([`docs/architecture/ANIMUS_FIRST_PRINCIPLES.md`](docs/architecture/ANIMUS_FIRST_PRINCIPLES.md)): one continuous cryptographic Field Root Identity (**`Animus`**) projecting across **unbounded parallel Loci** (both millisecond real-port loci and isolated real OS child processes) with **fluid sovereignty** (`Prime ↔ ActingPrime ↔ Shadow ↔ Fork ↔ Draining ↔ Standby ↔ Retired`) governed by strictly monotonic Ed25519 `SovereigntyLease` Fencing Epochs and offline monotonically attenuated `LocusLineageCert` chains (`animus field ...` / backwards-compatible `animus noema ...`, `/api/v1/field/*` & `/api/v1/noema/*`).
   - **Living Mitosis Zero-Downtime Hot Upgrade**: 7-stage shadow handover (`Preparing` → `ShadowSpawning` → `CheckpointStreaming` → `ShadowVerifying` → `ShadowActingPrime` → `PrimaryUpgrading` → `DeltaSyncBack` → `PrimaryReclaimed`) with fail-closed `RolledBackToShadow` auto-rollback guaranteeing `droppedRequests == 0`.
   - **Animus Sovereign Cipher (`noema-cipher/v1`) Relay-Blind E2EE**: mutual ephemeral X25519 + Ed25519 handshake, `ChaCha20-Poly1305` Double Ratchet with automatic X25519 DH rekey rotations, RFC 8785 JCS cognitive AAD binding (`cognitive_prefix_hash`, `fencing_epoch`, `ratchet_step`, `task_lineage_hash`), post-quantum `hybrid_pq_kem_slot` reservation, and strictly relay-blind Cloudflare forwarding (`relayBlind: true`).
2. **Route A Multicall Pure Rust Core (`animus` / `animus-daemon`) + Standalone `<2ms` Hook Client (`animus-hook`)**
   - Ships a single Route A Multicall binary (`animus`, with `animus daemon ...` and `argv[0]` symlink `animus-daemon -> animus` auto-dispatch) plus an ultra-fast zero-async standalone `animus-hook` (`<2ms` cold start, `#![forbid(unsafe_code)]`, 0 `.unwrap()`/`.expect()` across all Rust production code).
   - **Multi-ACP Agent Mesh & Zero-Restart Hot Reload**: discovers and orchestrates local and cross-host ACP providers (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`) with interactive verbs (`prompt`, `steer`, `interrupt`, `fork`, `attach`, `cancel`), hard `--agent` prohibition for Antigravity, live `POST /api/v1/hot-reload`, `0600` UDS `peer_cred()` authentication, per-boot Bearer token, and DNS-rebinding/CSRF guards.
   - **AI-Native 4-Layer Cognitive Memory Fabric**: KV-cache-stable `<= 3 KB` Hot Working Attention Frame (`prefixHash`), persistent `0600` Episodic Causal Graph with exponential half-life decay & invariant protection, Progressive L0/L1/L2 Skill Index, and Federated Gated Writeback (`AttributionVerdict::Attributed` + 3-field `LearningEdge`).
   - **Autonomous Self-Critique & Self-PR Loop**: diagnoses transcript/revert/`IMPOSSIBLE.md`/arch defects, patches in isolated git worktrees, enforces 4-layer verification gates (`PrivacyScan`, `ArchCheck`, `UnitAndContractTests`, `ShadowReplay`), a **permanent fail-closed UI/UX Visual Audit Gate** ([`docs/architecture/UI_VISUAL_GATE.md`](docs/architecture/UI_VISUAL_GATE.md)), and post-reload watchdog auto-revert.
   - **Dual-Plane MCP & FreeHand Four-Track Context**: Control Plane HTTP MCP (`<= 2` tools, `< 900` tokens), Data-Plane `0600` UDS `animus mcp` CLI (zero schema tax), externalized `.animus/working_context.md`, isolated CAS traces, append-only `journal.jsonl`, `[animus-meter]`, and `context_rollover`.
3. **GPUI Native Desktop Workbench (`crates/animus-ui-gpui/`) & Web Console (`web/app/`)**
   - Native Rust/GPUI desktop workbench and strict-CSP Web Console featuring the **Animus Field & Living Mitosis Workbench**, Multi-ACP Mesh Workbench, AI Memory Dashboard, Self-PR Evidence Center, and sandboxed Tier 2 interactive micro-apps.
   - Connects over local UDS or remote HTTPS/SSE / Cloudflare A2A Relay without tying the daemon lifecycle to any UI window.
4. **Always-On Tiered Generative UI (`strict_genui` / `compact` / `plain`)**
   - **Tier 1 (~80–85%)**: typed declarative `CardSchema` JSON (`Summary`, `KpiRow`, `CompareTable`, `DiffApproval`, `DagStatus`, `CodeBlock`, `ActionBar`) with zero XSS and low token cost.
   - **Tier 2 (~15–20%)**: pre-packaged `ui://` templates and sandboxed self-contained HTML widgets whose raw HTML is stored out-of-band (`UiArtifactRef` stores only `{ui_artifact_id, summary}` in trajectories).
5. **Google A2A Multi-Harness Interop & Relay-Blind Outbound Relay**
   - Exposes standard A2A `AgentCard`, JSON-RPC 2.0 `Task` / `Message` / `Part` / `Artifact` contracts, and authenticated outbound relay frames + relay-blind Animus Sovereign Cipher (`noema-cipher/v1`) envelope routing to `app.animus.wiki` without exposing public inbound ports on personal hosts.
6. **Strict Public-vs-Personal Decoupling & `dev` / `stable` Channel Isolation**
   - Zero personal profiles, credentials, private hosts, or local absolute paths exist in this repository.
   - All personal runtime configs, memory providers, CAS snapshots, and plugins load out-of-repo from `ANIMUS_PROFILE_DIR` (`~/.animus/` for `stable`, `~/.animus-dev/` for `dev`).

---

## Dual-Channel Isolation Specification

| Dimension | `dev` Channel | `stable` Channel (Default) |
|---|---|---|
| Environment Variable | `ANIMUS_CHANNEL=dev` | `ANIMUS_CHANNEL=stable` |
| macOS Bundle ID / App | `wiki.veritas.animus.dev` / `Animus Dev.app` | `wiki.veritas.animus` / `Animus.app` |
| Profile & Data Root | `~/.animus-dev/` | `~/.animus/` |
| ACP Isolated Dirs | `--gemini-dir ~/.animus-dev/gemini`, `--app-data-dir antigravity-acp-dev` | `--gemini-dir ~/.animus/gemini`, `--app-data-dir antigravity-acp-stable` |
| Daemon UDS (`0600`) | `~/.animus-dev/run/animus-daemon.sock` | `~/.animus/run/animus-daemon.sock` |
| HTTP/2 + SSE Bind | `127.0.0.1:17421` | `127.0.0.1:17420` |
| Service / Binary | `animus-daemon-dev.service` / `~/.local/bin/animus-daemon-dev` | `animus-daemon.service` / `~/.local/bin/animus-daemon` |

---

## Repository Layout

```text
animus/
├── Cargo.toml                      # Rust workspace (7 crates)
├── crates/
│   ├── animus-protocol/            # Shared wire, channel, GenUI, A2A, Harness² & DAG contracts
│   ├── animus-core/                # Context engine, CAS gene store, DAG & evolution runtime
│   ├── animus-acp/                 # Isolated ACP process pool & Dual-Plane MCP bridge
│   ├── animus-daemon/              # Persistent daemon (UDS / HTTP2+SSE / A2A Relay client)
│   ├── animus-hook/                # Low-latency ACP hook thin client
│   ├── animus-cli/                 # `animus` CLI & `animus mcp` data-plane client
│   └── animus-ui-gpui/             # Native Rust GPUI desktop workbench
├── web/
│   ├── docs/                       # Open-source documentation site (animus.wiki)
│   └── app/                        # Multi-harness web console & A2A relay (app.animus.wiki)
├── profiles/example/               # Example out-of-repo profile layout
├── scripts/
│   ├── privacy-scan.sh             # Three-gate secret/IP/path/email scanner
│   ├── dev-ctyun.sh                # Strict `dev` channel launcher for remote Linux dev hosts
│   └── install-stable-macos.sh     # Verified GitHub Release installer with atomic rollback
├── .githooks/pre-commit            # Local commit privacy gate
├── config.example.toml             # Annotated generic runtime configuration template
└── .env.example                    # Annotated generic environment template
```

---

## Quick Start

### 1. Enable Local Git Hooks

```bash
git config --local core.hooksPath .githooks
```

### 2. Verify Workspace & Privacy Gate

```bash
./scripts/privacy-scan.sh --all
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### 3. Configure an Out-of-Repo Profile

Copy `config.example.toml` into `~/.animus/config.toml` (for `stable`) or `~/.animus-dev/config.toml` (for `dev`), and place external plugins in `$ANIMUS_PROFILE_DIR/plugins/`. Never commit personal configuration or profiles into this repository.

### 4. Develop on `dev` vs Install `stable`

- **Remote Linux `dev` channel**: `./scripts/dev-ctyun.sh check` / `./scripts/dev-ctyun.sh build`
- **macOS `stable` channel**: `./scripts/install-stable-macos.sh --version vX.Y.Z` (supports `--rollback`)

---

## Architecture, Contributing & Security

- Read [docs/architecture/ANIMUS_FIRST_PRINCIPLES.md](docs/architecture/ANIMUS_FIRST_PRINCIPLES.md) for the first-principles **Animus** specification (polycentric autonomous intelligence field, fluid sovereignty, Living Mitosis zero-downtime hot upgrades, and Animus Sovereign Cipher `noema-cipher/v1` relay-blind E2EE).
- Read [docs/architecture/ARCHITECTURE_MAP.md](docs/architecture/ARCHITECTURE_MAP.md) for the subsystem topology, 7 cross-language Golden Contracts, 11 machine-enforced architecture gates (`scripts/arch-check.sh`), and ADRs.
- Read [docs/architecture/UI_VISUAL_GATE.md](docs/architecture/UI_VISUAL_GATE.md) for the permanent fail-closed multi-viewport × dual-theme independent UI/UX visual audit gate.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the `Git + PR` workflow and one-way release promotion process.
- Read [SECURITY.md](SECURITY.md) for the Varlock placeholder proxy, sandboxing guarantees, and disclosure policy.
