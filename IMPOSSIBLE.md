# IMPOSSIBLE.md — Verified Frontier Limits & Explicit Non-Goals

This ledger records hard physical, cryptographic, architectural, and verification boundaries in `animus` so agents and maintainers never waste cycles attempting impossible guarantees or shipping dishonest claims.

## 1. Hard Architectural & Physical Boundaries

1. **Strict `<2ms` Synchronous `animus-hook` vs. Async Runtime or Network I/O**
   - *Boundary*: `crates/animus-hook` runs synchronously on every IDE/CLI hook invocation with a hard `<2ms` latency budget and zero async runtime dependencies (`scripts/arch-check.sh` Gate 1 forbids `tokio` / async executors in `animus-hook`).
   - *Unlock Condition*: Keep `animus-hook` strictly synchronous and dependency-minimal; offload any network, persistence, or LLM orchestration to `animus-daemon` over local UDS/HTTP.

2. **Linux Cloud Verification vs. macOS Metal GPUI Rendering & Apple `.app` Signing**
   - *Boundary*: Headless Linux CI runners and cloud workstations cannot render macOS Metal (`crates/animus-ui-gpui`), execute `codesign --verify --deep --strict`, notarize `.dmg`/`.app` bundles, or exercise `launchctl` LaunchAgents.
   - *Unlock Condition*: Run Metal visual gates, code signing, notarization, and N-1 rollback checks on real macOS Apple Silicon / x86_64 hosts or dedicated macOS CI runners before claiming macOS release readiness.

3. **Relay-Blind Web Hub vs. Server-Side Plaintext Inspection**
   - *Boundary*: The Cloudflare Workers Web Relay (`web/app`) routes encrypted NSRP v1 envelopes and A2A frames without holding workspace private keys or decrypting end-to-end encrypted payloads on the edge. Server-side plaintext search or key-escrow decryption inside the relay is intentionally impossible.
   - *Unlock Condition*: Keep decryption and key custody strictly on paired local daemons and authorized clients; use explicit metadata envelopes only where protocol contracts permit.

4. **Zero Production `demo_snapshot` / Implicit Mock Fallback**
   - *Boundary*: `crates/animus-ui-gpui/src/demo_snapshot.rs` is restricted to tests/fixtures, and Web Console demo fixtures (`?demo=1`) require explicit user opt-in. Production surfaces must never silently fall back to synthetic demo hosts, fake sessions, or placeholder `undefined` labels when a daemon or hub is unreachable or returns an empty workspace.
   - *Unlock Condition*: Surface honest empty states, explicit HTTP error banners (`503`/`401`), and one-click user-initiated Demo or Pair flows.

5. **Deterministic Runtime Guards vs. Stochastic LLM Refusal Guarantees**
   - *Boundary*: Animus enforces deterministic Rust boundary checks (egress policy, redaction pipeline, fail-closed JWT/UDS auth, and `#![forbid(unsafe_code)]` L1 security ratchets), which cannot make probabilistic LLM outputs 100% immune to semantic prompt manipulation at the model layer.
   - *Unlock Condition*: Treat every model output and tool argument as untrusted input at the Rust/Worker boundary, and gate irreversible or secret-bearing actions behind explicit policy and HITL approvals.

## 2. Single-Unit 3-Round Circuit Breaker Registry

When a single engineering unit fails **3 consecutive** fix/verification rounds due to an external, physical, or architectural wall, stop looping and register the blocker below with its exact failure signature and unlock condition.

| Date | Unit / Scope | Failure Signature (3 Rounds) | Root Cause / Wall | Unlock Condition |
| --- | --- | --- | --- | --- |
| — | *(None currently tripped)* | — | — | — |
