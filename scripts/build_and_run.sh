#!/usr/bin/env bash
# ==============================================================================
# Animus Single-Entrypoint Build, Verify & Dev-Run Harness (scripts/build_and_run.sh)
#
# Follows the single-entrypoint local verification harness pattern:
#   --check   Run fmt, clippy (-D warnings), arch-check (11/11), L1 security, privacy-scan
#   --test    Run --check followed by full cargo test --workspace
#   --run     Build and start animus-daemon in isolated dev channel (never touches stable)
# ==============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODE=""
JOBS="${CARGO_BUILD_JOBS:-4}"
TARGET_DIR="${CARGO_TARGET_DIR:-}"

usage() {
  cat <<USAGE
Usage: $(basename "$0") <--check | --test | --run> [--jobs N] [--target-dir DIR]

Modes:
  --check            Run fmt, clippy (-D warnings), arch-check, Rust L1, and privacy-scan.
  --test             Run --check plus full cargo test --workspace.
  --run              Build and launch animus-daemon in isolated dev channel.

Options:
  --jobs N           Parallel cargo build jobs (default: 4 or CARGO_BUILD_JOBS).
  --target-dir DIR   Override CARGO_TARGET_DIR for isolated builds.
  -h, --help         Show this help message.
USAGE
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --check|--test|--run)
      if [[ -n "$MODE" ]]; then
        echo "[build_and_run] ERROR: specify only one mode (--check, --test, or --run)." >&2
        exit 2
      fi
      MODE="${1#--}"
      shift
      ;;
    --jobs)
      [[ $# -ge 2 ]] || { echo "[build_and_run] ERROR: --jobs requires a positive integer." >&2; exit 2; }
      JOBS="$2"
      shift 2
      ;;
    --target-dir)
      [[ $# -ge 2 ]] || { echo "[build_and_run] ERROR: --target-dir requires a directory path." >&2; exit 2; }
      TARGET_DIR="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "[build_and_run] ERROR: unknown argument '$1'. Run with --help for usage." >&2
      exit 2
      ;;
  esac
done

if [[ -z "$MODE" ]]; then
  echo "[build_and_run] ERROR: missing mode. Pass --check, --test, or --run." >&2
  usage >&2
  exit 2
fi

if ! [[ "$JOBS" =~ ^[1-9][0-9]*$ ]]; then
  echo "[build_and_run] ERROR: --jobs must be a positive integer (got '$JOBS')." >&2
  exit 2
fi

for bin in cargo bash python3; do
  if ! command -v "$bin" >/dev/null 2>&1; then
    echo "[build_and_run] ERROR: required tool '$bin' not found in PATH." >&2
    exit 2
  fi
done

export CARGO_BUILD_JOBS="$JOBS"
if [[ -n "$TARGET_DIR" ]]; then
  export CARGO_TARGET_DIR="$TARGET_DIR"
fi

cd "$REPO_ROOT"

run_check() {
  echo "[build_and_run] [1/5] cargo fmt --all -- --check"
  cargo fmt --all -- --check

  echo "[build_and_run] [2/5] bash scripts/arch-check.sh"
  bash scripts/arch-check.sh

  echo "[build_and_run] [3/5] bash scripts/check-rust-l1.sh crates"
  bash scripts/check-rust-l1.sh crates

  echo "[build_and_run] [4/5] bash scripts/privacy-scan.sh --all"
  bash scripts/privacy-scan.sh --all

  echo "[build_and_run] [5/5] cargo clippy --workspace --all-targets -- -D warnings"
  cargo clippy --workspace --all-targets -- -D warnings

  echo "[build_and_run] OK: --check passed."
}

case "$MODE" in
  check)
    run_check
    ;;
  test)
    run_check
    echo "[build_and_run] Running cargo test --workspace (jobs=$JOBS)..."
    cargo test --workspace
    echo "[build_and_run] OK: --test passed."
    ;;
  run)
    echo "[build_and_run] Building animus-daemon (dev channel)..."
    cargo build -p animus-daemon --bin animus-daemon
    echo "[build_and_run] Launching animus-daemon --channel dev..."
    exec cargo run -p animus-daemon --bin animus-daemon -- --channel dev
    ;;
esac
