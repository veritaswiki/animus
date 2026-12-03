# ADR-002: Rust Core Canonical Ownership and Zero-Async Hook Boundary

- **Status**: Accepted
- **Date**: 2026-12-03
- **Scope**: `Cargo.toml`, `crates/animus-{protocol,core,acp,daemon,hook,cli}/`

---

## Context

Phase 1 Rust workspace auditing identified three structural liabilities in `crates/`:

1. **Split-brain state ownership (`animus-daemon` bypassing `animus-core`)**:
   - `animus-daemon` declared `animus-core` in `Cargo.toml` yet invoked only a discarded `let _runtime = CoreRuntime::bootstrap(...)` in `main.rs`, maintaining parallel in-memory `HashMap` state for sessions, rollovers, approvals, and `revert_rate: Some(0.0)` while `animus-cli` wrote directly to disk via `animus-core`.
2. **Inverted crate dependency (`animus-daemon -> animus-hook`)**:
   - `crates/animus-daemon/Cargo.toml` depended on `animus-hook = { path = "../animus-hook" }` solely because `HookEvent`, `HookPayload`, `MAX_TIER2_HTML_BYTES`, and stateless hook evaluators (`evaluate_pre_tool_use`, `evaluate_post_tool_use`, `evaluate_stop_gate`) lived in `animus-hook/src/lib.rs` instead of `animus-protocol`.
   - This inverted the Layer 2 server -> thin-client direction and bypassed `[workspace.dependencies]`.
3. **Duplicated security/isolation primitives & workspace manifest drift**:
   - `SCRUB_ENV` existed in two drifted copies (`animus-core::secret_proxy` vs `animus-acp::config`, where `animus-acp` missed `GEMINI_`/`AUTH` and allowed `explicit_overrides` to bypass filtering).
   - Profile/channel resolution had three copies (`animus-core::profile` vs `animus-daemon/main.rs` missing `ensure_outside_repo`/`channel.mode`/`config.daemon.bind_addr` vs `animus-hook/main.rs` silently falling back to `Channel::Stable` and bypassing `ensure_isolated`).
   - `ContextMeter` rollover evaluation had three divergent copies; `--agent` flag guards had three copies; `sha256_hex` and POSIX `0700`/`0600` helpers were duplicated; JSONL persistence was repeated 4 times (3 missing `0600`); workspace dependencies had 12 manifest drift/dead-dep violations.

## Decision

1. **`animus-core` is the single canonical owner of persistent local runtime engines**:
   - `animus-core` owns `profile` (atomic `0600`/`0700` file writes, config load/validation, out-of-repo guards, config backup/rollback), `context` (4-track `WorkingContext`, `OutOfBandTraceStore`, `HumanJournal`, `DirectoryTrustGate`), `gene_store` (SHA-256 CAS + rollback), `evolution` (`EvolutionEngine`, `RevertTelemetry`, `IMPOSSIBLE.md`), `secret_proxy` (`SecretStore`, `VarlockProxy`), `mcp_gateway`, `memory`, and `dag`.
   - `animus-daemon` MUST delegate startup profile/config loading, session rollover persistence (`working_context.md` + `journal.jsonl`), `revert_rate` telemetry, atomic `0600` key/artifact file writes, and SHA-256 hashing to `animus-core` / `animus-protocol` rather than maintaining parallel copies.
   - `animus-daemon` keeps bounded in-memory projections for live HTTP/SSE/A2A/MCP connections backed by `animus-core` handles, avoiding a disruptive big-bang SQLite rewrite while eliminating split-brain state.
2. **Eliminate `animus-daemon -> animus-hook` by lifting Hook contracts to `animus-protocol::hook`**:
   - Move `HookEvent`, `HookInput` (aliased as `HookPayload`), `HookToolCall`, `HookOutput`, `HookDecision`, stateless `evaluate_pre_tool_use`, `evaluate_post_tool_use` (including `vault.toml` secret-file blocking), `evaluate_stop`, `is_render_ui_tool`, secret pattern detectors, and `generate_antigravity_hooks_json` into `crates/animus-protocol/src/hook.rs`.
   - Wave 1 switches `animus-daemon` and `animus-hook` to consume `animus_protocol::hook`, removing `animus-hook` from `animus-daemon`'s `[dependencies]` permanently.
3. **Preserve the `<2ms` zero-async red line for `animus-hook`**:
   - `animus-protocol` `[dependencies]` MUST remain strictly synchronous and lightweight (`chrono`, `serde`, `serde_json`, `sha2`, `thiserror`, `toml`). Crypto test crates (`ed25519-dalek`, `base64`) stay strictly in `animus-protocol` `[dev-dependencies]`.
   - `animus-hook` depends ONLY on `animus-protocol` (+ `anyhow`, `clap`, `serde`, `serde_json`) and uses blocking `std::os::unix::net::UnixStream` with a 250ms timeout.
   - `ChannelSpec::resolve_isolated` in `animus-protocol::channel` provides pure-std `~/` expansion, lexical normalization, strict `ANIMUS_CHANNEL` parsing (no silent fallback), and cross-channel checks for both `animus-hook` and `animus-core::profile`.
4. **Normalize root `Cargo.toml` `[workspace.dependencies]` and feature hygiene**:
   - Centralize all shared dependencies (`async-trait`, `base64`, `ed25519-dalek`, `reqwest`, `sha2`, `tempfile`, `url`) in root `[workspace.dependencies]`.
   - Remove zero-reference dead dependencies (`chrono` in `animus-acp`, `toml` in `animus-cli`, unused `tracing` in `animus-core`).
   - Strip binary-only `tokio` features (`rt-multi-thread`, `macros`, `signal`) from root `Cargo.toml`, enabling them only in binary crates (`animus-daemon`, `animus-cli`) and library `[dev-dependencies]`.
   - Gate `animus-acp` test mocks (`MockAcpTransport`, `MockTransportFactory`, `MockCommandExecutor`) behind `#[cfg(any(test, feature = "test-support"))]` in Wave 1.
5. **Decompose Rust God-Files along cohesive domain boundaries (zero public API breaks)**:
   - Wave 1 splits `a2a_server.rs` (1,945 LOC) into `a2a/{mod,card,tasks,http,sse}.rs`, `animus-cli/src/main.rs` (1,202 LOC) into `cmd/*.rs`, `context.rs` (1,176 LOC) into `context/{mod,working,trace,skills,meter}.rs`, and `evolution.rs` (1,028 LOC) into `evolution/{mod,engine,telemetry,impossible}.rs`, eliminating all production `.unwrap()` calls.

## Alternatives Considered (Deletion Test)

- **Rejected: Creating a 7th crate `animus-hook-protocol`**.
  - *Why rejected*: Adds workspace manifest boilerplate, versioning overhead, and extra crate plumbing when `animus-protocol` already exists as the zero-async Layer 0 contract crate.
- **Rejected: Making `animus-acp` depend on `animus-core` to share `SCRUB_ENV`**.
  - *Why rejected*: Pulls `reqwest`, `url`, `toml`, `base64` into `animus-acp`. Lifting pure-std `SCRUB_ENV` and `--agent` validation into `animus-protocol::security` keeps Layer 1 crates decoupled.

## Consequences

- **Positive**: Strict 3-layer Rust DAG with zero inverted edges; `cargo tree -p animus-hook --edges normal` stays free of `tokio`/`axum`/`reqwest`/`hyper`/`rustls`/`ed25519-dalek`.
- **Positive**: Single canonical implementations for `SCRUB_ENV`, `--agent` guard, `sha256_hex`, `truncate_utf8_bytes`, `ContextMeter::evaluate_rollover`, atomic `0600` I/O, and JSONL private append.
- **Deferred (non-blocking)**: Migrating daemon state to SQLite or proxying CLI writes over UDS when daemon is online is recorded in product decisions rather than bundled into this non-breaking refactor.
