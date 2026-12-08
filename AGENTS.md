# Animus Engineering Contract (`AGENTS.md`)

High-signal invariants for every coding agent working in this repository.

## Required Verification Gates

Run before committing any change (all must pass with zero violations):

```bash
bash scripts/arch-check.sh            # 11/11 enforceable architecture gates
bash scripts/check-rust-l1.sh crates  # Rust L1 security ratchet: 0 error(s)
bash scripts/privacy-scan.sh --all    # 0 secret / PII / local-path leaks
cargo test --workspace                # when touching crates/
```

## Rust L1 & Microkernel Invariants (0-Error Ratchet)

- **Memory safety**: `#![forbid(unsafe_code)]` on all crates/bins; never introduce `unsafe` without preceding `// SAFETY:` (Gate 8 & 11).
- **No production panics**: zero `.unwrap()` / `.expect()` in production code — return `Result` and propagate with `?` (escape hatch `// INVARIANT:` only for provable invariants).
- **UTF-8 & slice safety**: avoid direct range slicing (`&s[..n]`, `buf[a..b]`) on untrusted/UTF-8 data; use `.get(..)` or char-boundary helpers (`// SLICE-SAFE:` only when proven).
- **Async executor hygiene**: never call `std::sync::{Mutex,RwLock}`, `std::thread::sleep`, or `std::fs::*` in async files; use `tokio::sync`, `tokio::fs`, or `tokio::task::spawn_blocking` (or annotate `// ASYNC-SYNC-OK:`).
- **Secret zeroization**: use `zeroize` for secret-bearing types; never hand-roll `ptr::write_bytes` or bypass `Drop` with `mem::forget`/`ManuallyDrop::new`/`Box::leak`.
- **Anti-God-File ceiling**: all new or refactored production files must stay `<= 750` LOC; never grow ratcheted files in `scripts/arch-check.sh`.
- **Zero prose comments**: production code must contain zero human prose comments (`//`, `///`, `//!`, `/* */`, `#`); rely on self-explanatory naming, types, and structure, keeping ONLY machine-parsed compiler/L1 directives (`// SAFETY:`, `// INVARIANT:`, `// SLICE-SAFE:`, `// ASYNC-SYNC-OK:`, `@ts-*`, `SPDX`). Track `total_loc` and non-comment `code_sloc` separately during code-reduction accounting.

## Product & Runtime Red Lines

- **`animus-hook` `<2ms` budget**: keep `crates/animus-hook` strictly synchronous and dependency-minimal (zero async runtime; enforced by Gate 1).
- **No production mock/demo fallback**: Web Console demo fixtures (`?demo=1`) require explicit user opt-in; production UI must never silently fall back to synthetic demo snapshots.
- **Cross-language SSOT**: keep `Cargo.toml` version, `contracts/` schemas/golden fixtures, `web/` (TS), and `android/` (Kotlin) synchronized (Gates 5, 6, 9).
- **Supply-chain pinning**: external GitHub Actions in `.github/workflows/*.yml` must pin 40-hex commit SHAs (Gate 10).

## Delivery & Three-Lane SSOT

- **Green-lane PRs**: Reversible `feature`/`fix`/`chore` PRs are authorized to `git push`, squash-merge, and immediately clean up their worktree once all local gates, GitHub CI, and (for UI/layout changes) `xhigh` 2× DPR dual-state blind review pass (narrow explicit exemption only for pure computed-value-equivalent CSS token swaps).
- **Red-lane (explicit human approval required)**: Deleting top-level components, publishing releases, or restarting/mutating `animus-daemon.service`.
- **Zero-leak hygiene**: Never commit secrets, Tailscale CGNAT IPs, hardcoded local home paths, or `@local` emails (`.githooks/pre-commit` enforces `privacy-scan.sh --staged`).
