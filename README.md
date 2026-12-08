# Animus

[animus.wiki](https://animus.wiki) · [app.animus.wiki](https://app.animus.wiki) · [Architecture](#architecture) · [Formal Invariants](#formal-invariants--verified-boundaries) · [Quick Start](#quick-start) · [Non-Goals](#non-goals-limitations--docs-index)

**Self-Evolving Generative UI & Multi-Harness Agent Runtime** built in pure Rust (`#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in production), uniting a multi-ACP agent mesh, Google A2A v1.0.1 interoperability, relay-blind E2EE (`noema-cipher/v1`), zero-downtime Living Mitosis hot upgrades, a unified strict-CSP Web Console (embedded in `animus-daemon` and deployed at `app.animus.wiki`), and hot-pluggable `ArcSwap` memory and secret providers.

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/animus-arch-dark.svg">
  <img src="docs/assets/animus-arch-light.svg" alt="Animus Architecture" width="100%">
</picture>

Animus is structured as a four-layer polycentric runtime in which one cryptographic Field Root Identity projects across unbounded parallel Loci without binding the daemon lifecycle to any single UI surface or external provider:

1. **Multi-Harness Runtime**: Orchestrates local and cross-host ACP agents (`antigravity`, `claude-code`, `codex`, `pi`, `opencode`, `custom`) with six interactive verbs (`prompt`, `steer`, `interrupt`, `fork`, `attach`, `cancel`), hard `--agent` prohibition for Antigravity, modular Google A2A v1.0.1 wire contracts (`crates/animus-protocol/src/a2a/`), and relay-blind `noema-cipher/v1` E2EE (mutual X25519 + Ed25519 handshake, ChaCha20-Poly1305 Double Ratchet, RFC 8785 JCS cognitive AAD, and `hybrid_pq_kem_slot` reservation).
2. **Living Mitosis & Polycentric Field**: Executes 7-stage shadow handover hot upgrades (`Preparing` → `ShadowSpawning` → `CheckpointStreaming` → `ShadowVerifying` → `ShadowActingPrime` → `PrimaryUpgrading` → `DeltaSyncBack` → `PrimaryReclaimed`) with fail-closed `RolledBackToShadow` auto-rollback (`droppedRequests == 0`), monotonic Ed25519 `SovereigntyLease` fencing epochs, and offline attenuated `LocusLineageCert` chains, rendered in the unified strict-CSP Web Console (`web/app/`, served directly by `animus-daemon` and Cloudflare Workers) via tiered Generative UI (Tier 1 declarative `CardSchema` + Tier 2 sandboxed out-of-band `ui://` micro-apps).
3. **Hot-Pluggable SPI (`ArcSwap`)**: Decouples cognitive memory and credential custody behind lock-free `ArcSwap` trait boundaries—`MemoryProvider` connects to any pluggable external HTTP+MCP memory engine (`ExternalMemoryProvider`) with a zero-dependency `SessionFrame` fallback (`<= 3 KB` KV-cache-stable hot working frame), while `SecretProvider` / `IdentityProvider` defaults to `Clavis` with `op://` and `bw://` resolvers and single-pass longest-match-first Varlock response redaction.
4. **Lethal Trifecta Egress Guard & Single-Entry Harness**: Breaks the private-data + untrusted-input + external-egress trifecta via `DAG Closed Lane` isolation, fail-closed SSRF and domain allowlist enforcement, Anthropic MCP 4 Laws hygiene (Control Plane `<= 2` tools / `< 900` tokens, Data Plane `0600` UDS `animus mcp` CLI), and the single-entrypoint `scripts/build_and_run.sh` verification harness.

## Formal Invariants & Verified Boundaries

Every architectural and security boundary below is anchored to merged commits, deterministic property tests, bounded model checks (`docs/FORMAL_INVARIANTS.md`), or machine-enforced CI gates (`scripts/arch-check.sh` 11/11):

| Capability / Boundary | Verification Anchor | Concrete Guarantee |
| --- | --- | --- |
| **Core Memory Decoupling & `ArcSwap` Memory SPI** | `e6353a9` (`#43`) | Retired legacy external memory coupling; added lock-free `ArcSwap` `MemoryProvider` SPI and zero-dep `<= 3 KB` `SessionFrame` (`prefixHash`). |
| **Hot-Pluggable `Secret` & `Identity` SPI** | `d099f8a` (`#44`) | Runtime-swappable `ArcSwap` `SecretProvider` & `IdentityProvider` (default `Clavis` ES256/EdDSA, `op://` / `bw://`) with `INV-4` Varlock redaction. |
| **Pluggable `ExternalMemoryProvider` Wiring** | `64c3010` (`#45`) | First-class HTTP `/v1/*` + Streamable HTTP `/mcp` external memory adapter wiring with live integration and fallback parity. |
| **Clavis Edge Gateway `/api/v1/gateway/*` Alignment** | `8cd8df6` (`#46`) | Aligned Clavis Edge Gateway routes to `/api/v1/gateway/*` with 404 fail-closed negative regression coverage. |
| **Lethal Trifecta Egress Guard & MCP 4 Laws** | `74e211f` (`#47`) | `DAG Closed Lane` isolation, fail-closed SSRF & domain allowlist egress filter, Anthropic MCP 4 Laws compliance, and `scripts/build_and_run.sh`. |
| **Modular Google A2A v1.0.1 Contracts** | `crates/animus-protocol/src/a2a/` | Split `AgentCard`, JSON-RPC 2.0 `Task`/`Message`/`Part`/`Artifact`, and relay attestation envelopes into cohesive modules backed by golden fixtures. |
| **Bounded Model Checks & Property Proofs** | `docs/FORMAL_INVARIANTS.md` | Exhaustive BMC over all 65,536 4-node digraphs (`INV-1`), 5,461 circuit-breaker traces (`INV-2`), differential skill-index oracle (`INV-3`), and 500–2,000 adversarial cases (`INV-4`–`INV-8`). |
| **Route A Multicall & Hook Red Line** | `scripts/arch-check.sh` (11 Gates) | Single `animus` multicall binary (`animus-daemon -> animus`), `<2ms` zero-async `animus-hook`, `#![forbid(unsafe_code)]`, and zero `.unwrap()`/`.expect()` in production Rust. |

### Dual-Channel Isolation (`dev` vs `stable`)

All personal configs, credentials, memory backends, CAS snapshots, and plugins load out-of-repo from `ANIMUS_PROFILE_DIR`. Channels never share sockets, ports, or profile roots:

| Dimension | `dev` Channel | `stable` Channel (Default) |
| --- | --- | --- |
| Environment Variable | `ANIMUS_CHANNEL=dev` | `ANIMUS_CHANNEL=stable` |
| Profile & Data Root | `~/.animus-dev/` | `~/.animus/` |
| Daemon UDS (`0600`) | `~/.animus-dev/run/animus-daemon.sock` | `~/.animus/run/animus-daemon.sock` |
| HTTP/2 + SSE Bind | `127.0.0.1:17421` | `127.0.0.1:17420` |
| Service / Binary | `animus-daemon-dev.service` / `~/.local/bin/animus-daemon-dev` | `animus-daemon.service` / `~/.local/bin/animus-daemon` |

## Quick Start

Enable the local privacy pre-commit hook and run the single-entrypoint verification harness:

```bash
git config --local core.hooksPath .githooks

# 1. Static verification: fmt, 11 arch gates, Rust L1 security, privacy-scan, clippy (-D warnings)
bash scripts/build_and_run.sh --check

# 2. Full verification: --check + cargo test --workspace
bash scripts/build_and_run.sh --test

# 3. Launch isolated dev daemon (never touches stable) or run stable daemon directly
bash scripts/build_and_run.sh --run
animus daemon
```

Copy `config.example.toml` to `~/.animus/config.toml` (`stable`) or `~/.animus-dev/config.toml` (`dev`) before starting `animus daemon`. Never commit personal profiles, keys, or host overrides into this repository.

## Non-Goals, Limitations & Docs Index

### Non-Goals & Current Limitations

- **No in-repo personal state**: Personal profiles, private hosts, credentials, and local absolute paths are strictly forbidden and blocked by `scripts/privacy-scan.sh --all`.
- **No public inbound ports on personal hosts**: Cross-device orchestration uses authenticated outbound relay frames and `noema-cipher/v1` relay-blind envelopes (`relayBlind: true`) rather than exposing daemon ports to the public internet.
- **No silent UI drift**: Changes touching UI surfaces (`web/`, `genui`) cannot bypass the fail-closed dual-theme multi-viewport visual audit gate (`docs/architecture/UI_VISUAL_GATE.md`).
- **No implicit cross-channel migration**: `dev` and `stable` maintain disjoint UDS paths, ports, and profile directories; promotions flow strictly through verified releases (`CONTRIBUTING.md`).

### Living Documentation Index

- [docs/architecture/ANIMUS_FIRST_PRINCIPLES.md](docs/architecture/ANIMUS_FIRST_PRINCIPLES.md) — Polycentric Field theory, fluid sovereignty, Living Mitosis, and `noema-cipher/v1` E2EE specification.
- [docs/FORMAL_INVARIANTS.md](docs/FORMAL_INVARIANTS.md) — Bounded model checks (`INV-1`–`INV-8`), property proofs, and adversarial counterexample log.
- [BENCHMARKS.md](BENCHMARKS.md) — Authoritative cross-system OWASP AST10 red-team & chaos fault-injection suite (`Animus ↔ External Memory Engine ↔ Clavis-Test`).
- [docs/architecture/UI_VISUAL_GATE.md](docs/architecture/UI_VISUAL_GATE.md) — Fail-closed dual-theme multi-viewport UI/UX visual audit gate.
- [docs/architecture/ARCHITECTURE_MAP.md](docs/architecture/ARCHITECTURE_MAP.md) — Subsystem topology, cross-language golden contracts, and machine-enforced gates.
- [DESIGN.md](DESIGN.md) — VeritasWiki v2.0 three-theme visual system (Crisp White Studio, Warm Paper Editorial, Carbon Noir Workbench).
- [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) — Workflow, release promotion, Varlock secret proxy guarantees, and disclosure policy.
