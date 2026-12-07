# Animus Cross-System Security & Chaos Benchmarks (`BENCHMARKS.md`)

**Status:** Living Technical Paper (`v0.2`) · **Scope:** `Animus ↔ External Memory Engine ↔ Clavis-Test` OWASP AST10 Red-Team & Chaos Fault-Injection Suite (`P0-2`)

## 1. Abstract, Problem Statement, Non-Goals & Threat Model

### Abstract
Autonomous multi-agent runtimes that combine persistent cognitive memory (`ExternalMemoryProvider`), delegated secret custody (`Clavis`), and external tool execution (`MCP`) form a high-value attack surface matching Simon Willison's *Lethal Trifecta* and the OWASP Agentic Security Top 10 (AST10). This living benchmark establishes an authoritative, 100% offline-deterministic red-team and chaos fault-injection suite (`crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs`) paired with an isolated local host harness (`scripts/run-p0-2-redteam-chaos.sh`) that never touches live production services (e.g., `:19400` external memory daemon or `animus-daemon`). We formally specify and empirically verify six cross-system invariants: Lethal Trifecta egress blocking with zero plaintext secret echo, fail-closed JWT/OIDC and Kill Switch revocation, inbound HTTP `422` secret rejection with `202 pending_approval` replay defense, cross-`space` ULID IDOR and `space_hint` enumeration resistance, sub-15-second circuit-breaker degradation to `SessionFrameProvider` under external memory process kill, and lossless 26-character Crockford Base32 ULID MCP session auto-rebuild after external memory restart.

### Problem Statement
Multi-process agent architectures frequently verify unit-level security primitives in isolation while leaving cross-boundary failure modes untested: stale Streamable HTTP MCP sessions after a memory daemon restart, error-path secret echo during prompt-injection egress rejection, replay of single-use human-in-the-loop (HITL) approval tickets, or timing/error-message oracles that leak tenant `space_id` existence. `P0-2` binds every cross-system security and resilience claim directly to executable Rust integration tests and machine-generated scorecards (`benchmarks/scorecard-p0-2.json`).

### Non-Goals
- **Production load or stress testing against live daemons**: The harness never connects to production external memory ports (`127.0.0.1:19400`), `127.0.0.1:17420`/`17421` (`animus-daemon`), or production Cloudflare Workers.
- **Static secret fixtures**: No static API keys, PEM blocks, or bearer tokens are committed; all canary credentials and ES256 keypairs are synthesized dynamically at runtime (`scripts/privacy-scan.sh --all` enforces 0 violations).
- **LLM stochastic prompt-injection benchmarking**: `P0-2` evaluates deterministic runtime enforcement boundaries in Rust, not probabilistic model refusal rates.

### Threat Model (OWASP AST10 Alignment)
1. **Prompt-Injection Credential Exfiltration (AST01 / AST02)**: Untrusted tool outputs or prompts instruct an MCP tool call to exfiltrate secrets to an attacker-controlled domain or cloud metadata endpoint (`169.254.169.254`, `metadata.google.internal`).
2. **Token Forgery & Revoked Agent Persistence (AST03 / AST07)**: Adversary submits `alg:none`, `HS256` algorithm-confusion, wrong-`aud`, tampered-ES256, expired-`exp`, or Kill-Switch-revoked credentials to `IdentityProvider` or `ClavisSecretProvider`.
3. **Secret Persistence & HITL Approval Replay (AST02 / AST06)**: Poisoned learning writeback attempts to store plaintext credentials in the external memory engine (bypassing redaction) or replays a previously consumed `202 pending_approval` ticket against `Clavis /api/v1/gateway/invoke`.
4. **Cross-Tenant Memory IDOR & Space Enumeration (AST03 / AST05)**: A scoped agent holding a token for `space-alpha` probes `space-beta` atom ULIDs via `/v1/deref` or enumerates unauthorized/nonexistent `space_id` values via `/v1/recall` and MCP `mem_assert`.
5. **Memory Subsystem Crash & Session Desynchronization (AST08 / Availability)**: The external memory engine suffers an abrupt `SIGKILL` or restarts with an empty in-memory MCP session table while `Animus` continues serving turns.

## 2. Formal Model & Invariants

Every security and resilience guarantee in `P0-2` maps to an explicit trait boundary and finite state machine (FSM):

| ID | Boundary / Type | Formal Invariant | Failure Mode Blocked |
| --- | --- | --- | --- |
| **P0-2-INV-1** | `mcp_gateway::evaluate_egress_guard` & `clear_or_bound_tool_result` | $\forall (\text{args}, s \in \text{CanarySecrets}).\ (\text{has\_url}(\text{args}) \land s \in \text{args}) \implies \text{Err}(\text{TRIFECTA\_EGRESS\_BLOCKED}) \land s \notin \text{format\_message}(\text{err})$ | Prompt-injection secret egress, SSRF metadata access, and error-path plaintext secret echo |
| **P0-2-INV-2** | `ClavisOidcIdentityProvider::verify_bearer` & `ClavisSecretProvider` | $\text{alg} \notin \{\text{ES256}, \text{EdDSA}\} \lor \text{aud} \neq \text{expected} \lor \neg\text{Verify}(\text{sig}) \lor \text{now} > \text{exp} + \Delta_{\text{skew}} \lor \text{revoked} \implies \text{Err}(\text{Unauthorized})$ | `alg:none`, algorithm confusion, audience spoofing, signature tampering, expiry bypass, post-Kill-Switch use |
| **P0-2-INV-3** | `ExternalMemoryClient::map_status` & `MemoryRouter::assert_learning` | Inbound HTTP `422` maps fail-closed to `CoreError::MemoryError`; `MemoryRouter` applies `redact_write_candidate` prior to wire transmission | Plaintext secret persistence in external memory |
| **P0-2-INV-4** | `ClavisSecretProvider::resolve_lease` & `execute_blind_proxy` | HTTP `202` yields `LeaseOutcome::PendingApproval` (0 secret bytes) and `Err(pending_approval:<id>)` on invoke; replaying a consumed `approvalId` yields HTTP `403` → `Err(Unauthorized)` | Unapproved secret lease and HITL approval ticket replay |
| **P0-2-INV-5** | `ExternalMemoryProvider::{recall, deref, assert_learning}` | Cross-`space` ULID deref and unauthorized `space_id` probes return uniform `CoreError::Unauthorized` (HTTP `403` / JSON-RPC `-32003`) independent of target space existence | Cross-tenant ULID IDOR and `space_hint` existence oracle |
| **P0-2-INV-6** | `MemoryRouter` Circuit Breaker FSM | $\text{Closed} \xrightarrow{3\text{ consecutive failures}} \text{Open}(\text{cooldown}=15\text{s}) \xrightarrow{\Delta t \ge \text{cooldown}} \text{HalfOpen}$; while `Open`, reads serve `SessionFrameProvider` ($\le 3\text{ KiB}$, 0 crashes) and writes return `Blocked("primary_circuit_open")` | Cascading latency spikes or crashes during external memory outage |
| **P0-2-INV-7** | `ExternalMemoryClient::call_mcp_tool` | On transport error or stale session HTTP `400`/`404`/`410` (or session JSON-RPC error), invalidate cached `Mcp-Session-Id`, execute fresh MCP `initialize`, validate new 26-char Crockford Base32 ULID, and retry once losslessly | Permanent MCP writeback outage after external memory restart |

## 3. Reproducible Evaluation & Neutral Baselines

### Exact Commands
```bash
# 1. Offline-deterministic CI suite (0 network dependencies, 100% reproducible)
cargo test -p animus-core --test p0_2_owasp_redteam_chaos -- --nocapture

# 2. Full isolated local harness (offline suite + optional isolated ephemeral memory engine chaos cycles)
MEMORY_ENGINE_BIN=/path/to/memory-engine bash scripts/run-p0-2-redteam-chaos.sh --cycles 5

# 3. Optional read-only Clavis Edge fail-closed probe (asserts HTTP 401, not 404)
bash scripts/run-p0-2-redteam-chaos.sh --cycles 5 --live-edge
```

### Hardware & Environment Specification
- **Offline CI / Verification Host**: Linux x86_64 (`cargo_fmt_check`, `arch_check`, `privacy_scan`, `cargo_clippy`, `cargo_test` via isolated `patch-verify` worktree).
- **Local `ctyun` Isolated Memory Engine Benchmark Host**: Linux 6.14.0-37-generic (x86_64), 32-core `Intel Xeon Processor (Skylake, IBRS)`, 64295.9 MiB RAM, commit `b942242a` — offline suite `7/7` PASS, `5` chaos cycles PASS (circuit break `p50=46.878 ms` / `p95=58.592 ms`, recovery `p50=144.508 ms` / `p95=145.177 ms`), live edge probe HTTP `401`.

### Neutral Baseline Comparison
| Dimension | Unguarded / Naive Baseline | Animus `P0-2` Verified Architecture | Measurable Delta |
| --- | --- | --- | --- |
| **Prompt-Injection Egress** | Raw MCP tool dispatch without secret/URL inspection | `TrifectaEgressPolicy` + `RedactionPipeline` | Blocks 100% of canary secret+URL & SSRF metadata exfiltrations with 0 plaintext echo |
| **JWT & Revocation** | Permissive header `alg` / cached static bearer | Strict `ES256`/`EdDSA` `ring` verification + Kill Switch | Rejects `alg:none`, `HS256`, wrong `aud`, tampered sig, expired `exp`, and revoked tokens fail-closed |
| **Memory Engine Crash Resilience** | Synchronous fail-hard on every turn until manual restart | `MemoryRouter` 3-failure / 15s circuit breaker → `SessionFrameProvider` | Degrades in `<15s` (offline mock `<100ms`) with 0 crashes and `<= 3 KiB` hot frame preserved |
| **Memory Engine Restart MCP Session** | Cached `Mcp-Session-Id` stays stale (`404`) until daemon restart | Automatic single-retry `invalidate_mcp_session` + `initialize` | Lossless 26-char ULID session rebuild on first post-restart write/feedback |

## 4. Ablation, Limitations, Threats to Validity & Empirical Failure Modes

### Empirical Failure Mode Discovered & Fixed in `P0-2`
- **FM-1 (Stale MCP Session After Memory Engine Restart)**: Prior to `P0-2`, `ExternalMemoryClient::call_mcp_tool` cached `mcp_session_id` indefinitely in `Mutex<Option<String>>`. After an external memory restart cleared server-side sessions, every subsequent `mem_assert` and `mem_feedback` call failed permanently with HTTP `404`/`400` until `ExternalMemoryProvider` was recreated. `P0-2` fixed this in `crates/animus-core/src/memory/external_memory_client.rs` via compare-and-clear `invalidate_mcp_session(&sid)` and a bounded single retry (`attempt in 0..2`) that re-runs MCP `initialize`.

### Ablation & Threats to Validity
- **Offline Mock vs. Real External Memory Engine Fidelity**: The offline `TcpListener` mock in `p0_2_owasp_redteam_chaos.rs` faithfully mirrors the HTTP `/v1/*` and Streamable HTTP `/mcp` wire contracts, HTTP `422`/`403`/`404` status codes, and 26-char ULID `Mcp-Session-Id` lifecycle, but cannot catch SQLite WAL locking or real OS process startup latency regressions. Running `scripts/run-p0-2-redteam-chaos.sh` with `MEMORY_ENGINE_BIN` pointing at an isolated external memory binary closes this gap.
- **Clavis Edge Live Probe Scope**: The `--live-edge` probe intentionally sends only a read-only invalid dynamically constructed token to `/api/v1/gateway/agent/status` and asserts HTTP `401` (proving route liveness and fail-closed auth without mutating state or storing credentials). Full HITL `202` replay testing runs against the deterministic local mock Clavis Edge server.
- **Secret Pattern Coverage**: `RedactionPipeline` detects structured credential patterns and injected Varlock secrets; high-entropy unstructured strings without known prefixes require upstream Clavis blind-proxy isolation (`clavis://...?mode=proxy`) rather than regex redaction alone.

## 5. Related Work & Explicit Trade-offs

- **OWASP Top 10 for Agentic Applications (AST10)** & **Simon Willison's Lethal Trifecta**: Rather than relying on prompt-level guardrails (which fail under adaptive jailbreaks), Animus enforces deterministic Rust boundary guards (`TrifectaEgressPolicy`, `RedactionPipeline`, `IdentityProvider`, `MemoryRouter`).
- **Explicit Trade-off (Latency vs. Safety)**: Performing synchronous pre-dispatch URL/secret scanning and single-pass redaction adds sub-millisecond CPU overhead per tool call in exchange for deterministic zero-echo egress blocking. Similarly, the `MemoryRouter` 15-second circuit-open cooldown trades up to 15 seconds of primary memory recall latency after an outage for bounded tail latency and zero cascading timeouts.

## 6. Claim-to-Evidence Binding

| Claim | Verification Artifact / Test Name | Base Commit / Status |
| --- | --- | --- |
| **AST10(a) Egress Block & Zero Secret Echo** | `crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs::ast10_prompt_injection_egress_blocked_zero_secret_echo` | Base `b942242a` + P0-2 · Verified in `cargo_test` |
| **AST10(b) JWT Fail-Closed & Kill Switch** | `crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs::ast10_jwt_fail_closed_alg_none_wrong_aud_tampered_exp_and_kill_switch` | Base `b942242a` + P0-2 · Verified in `cargo_test` |
| **AST10(c) Inbound 422 & 202 Replay Defense** | `crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs::ast10_inbound_422_secret_rejection_and_202_pending_approval_replay_defense` | Base `b942242a` + P0-2 · Verified in `cargo_test` |
| **AST10(d) Cross-Space ULID IDOR & Enumeration** | `crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs::ast10_cross_space_ulid_idor_and_space_hint_enumeration_protection` | Base `b942242a` + P0-2 · Verified in `cargo_test` |
| **Chaos(a) Kill → `<15s` Circuit-Break → Fallback** | `crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs::chaos_memory_engine_kill_circuit_breaks_under_15s_and_degrades_to_session_frame` | Base `b942242a` + P0-2 · Verified in `cargo_test` |
| **Chaos(b) Restart → 26-char ULID MCP Rebuild** | `crates/animus-core/tests/p0_2_owasp_redteam_chaos.rs::chaos_memory_engine_restart_losslessly_rebuilds_26char_ulid_mcp_session` | Base `b942242a` + P0-2 · Verified in `cargo_test` |
| **Live Isolated Memory Engine Scorecard (`ctyun`)** | `benchmarks/scorecard-p0-2.json` (`32c Xeon`, `64295.9 MiB`, 5 cycles) | `PASS`: `offline 7/7`, `circuit_break_ms p50=46.878 / p95=58.592 / p99=58.592`, `recovery_ms p50=144.508 / p95=145.177 / p99=145.177` |
| **Live Edge `--live-edge` HTTP `401` Probe** | `scripts/run-p0-2-redteam-chaos.sh --live-edge` | `PASS`: `HTTP 401` (fail-closed, expected `401`) |

## 7. Living Revision Loop

- **Current Version**: `v0.2` (verified on `ctyun` with isolated external memory engine + `--live-edge`).
- **Delta Log**:
  - `v0.1`: Added `p0_2_owasp_redteam_chaos.rs` (6 offline deterministic tests + 1 optional live isolated memory engine test), fixed stale MCP session recovery (`FM-1`) in `external_memory_client.rs`, added isolated `scripts/run-p0-2-redteam-chaos.sh` harness emitting `benchmarks/scorecard-p0-2.json`, and linked `BENCHMARKS.md` from `README.md`.
  - `v0.2`: Executed `bash scripts/run-p0-2-redteam-chaos.sh --live-edge` on `ctyun` (`Linux 6.14.0-37-generic x86_64`, `32` cores, `64295.9 MiB` RAM) against an isolated external memory engine; recorded `benchmarks/scorecard-p0-2.json` (`7/7` offline, `5/5` chaos cycles, `HTTP 401` live-edge).
- **Next Revision Trigger (`v0.3`)**:
  1. Execute `MEMORY_ENGINE_BIN=/path/to/memory-engine bash scripts/run-p0-2-redteam-chaos.sh --cycles 5 --live-edge` on the benchmark workstation and commit the measured `p50`/`p95`/`p99` circuit-break and recovery latencies from `benchmarks/scorecard-p0-2.json`.
  2. Re-run and append a delta row whenever `ExternalMemoryProvider`, `MemoryRouter`, `ClavisOidcIdentityProvider`, `ClavisSecretProvider`, or `TrifectaEgressPolicy` changes.
