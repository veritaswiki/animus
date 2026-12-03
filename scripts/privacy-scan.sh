#!/usr/bin/env bash
# ==============================================================================
# Animus Privacy & Secret Gate Scanner (Gate 2: pre-commit / Gate 3: CI)
# Scans staged blobs (--staged) or the entire repository (--all) for:
#   - API keys, OAuth/PAT tokens, private keys, bearer credentials
#   - Tailscale CGNAT IPv4 addresses (100.64.0.0/10, allowing only the CIDR label)
#   - Hardcoded machine-specific absolute home paths
#   - Local placeholder emails (*@local) and non-allowlisted personal emails
#   - Forbidden personal profile / secret / transcript file paths
# ==============================================================================
set -euo pipefail

MODE="all"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --staged)
      MODE="staged"
      shift
      ;;
    --all)
      MODE="all"
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--staged | --all]"
      exit 0
      ;;
    *)
      echo "[privacy-scan] Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

if ! command -v python3 >/dev/null 2>&1; then
  echo "[privacy-scan] ERROR: python3 is required." >&2
  exit 2
fi

REPO_ROOT="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"

python3 - "${MODE}" "${REPO_ROOT}" <<'PYEOF'
import os
import re
import subprocess
import sys
from pathlib import Path

mode = sys.argv[1]
repo_root = Path(sys.argv[2])

ALLOWED_EMAIL_DOMAINS = {
    "example.com",
    "example.org",
    "example.net",
    "users.noreply.github.com",
    "animus.wiki",
}

FORBIDDEN_PATH_PATTERNS = [
    ("forbidden-env-file", re.compile(r"(^|/)\.env(\.[^/]+)?$")),
    ("forbidden-personal-profile", re.compile(r"(^|/)profiles/personal(/|$)")),
    ("forbidden-local-override", re.compile(r"\.local(\.[^/]+)?$")),
    ("forbidden-animus-runtime-dir", re.compile(r"(^|/)\.animus($|-|/)")),
    ("forbidden-key-material", re.compile(r"\.(key|pem|p12|pfx)$", re.IGNORECASE)),
    ("forbidden-auth-file", re.compile(r"(^|/)(auth|credentials)\.json$")),
    ("forbidden-transcript", re.compile(r"(^|/)transcript[^/]*\.jsonl$")),
]

PRIVATE_KEY_RE = re.compile(
    "-----BEGIN " + r"(?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY-----"
)

SECRET_PATTERNS = [
    ("openai-or-anthropic-key", re.compile(r"\bsk-(?:proj-|ant-)?[A-Za-z0-9_-]{20,}\b")),
    ("github-token", re.compile(r"\bgh[pousr]_[A-Za-z0-9]{30,}\b")),
    ("github-fine-grained-pat", re.compile(r"\bgithub_pat_[A-Za-z0-9_]{30,}\b")),
    ("google-api-key", re.compile(r"\bAIza[0-9A-Za-z_-]{35}\b")),
    ("aws-access-key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("slack-token", re.compile(r"\bxox[baprs]-[0-9A-Za-z-]{10,}\b")),
    ("private-key-header", PRIVATE_KEY_RE),
    ("bearer-token", re.compile(r"\bBearer\s+[A-Za-z0-9._~+/=-]{24,}\b")),
]

TAILSCALE_IP_RE = re.compile(
    r"\b100\.(?:6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\."
    r"(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\."
    r"(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\b"
)
CIDR_NET_ADDR = ".".join(["100", "64", "0", "0"])

ABS_HOME_PATH_PATTERNS = [
    ("hardcoded-unix-home-path", re.compile(r"(?<![A-Za-z0-9_])/(?:home|Users)/[A-Za-z0-9._-]+/")),
    ("hardcoded-win-home-path", re.compile(r"[A-Za-z]:\\Users\\[A-Za-z0-9._-]+\\")),
]

LOCAL_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@local\b", re.IGNORECASE)
GENERIC_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b")

PLACEHOLDER_BEARER_HINTS = ("YOUR_", "EXAMPLE", "PLACEHOLDER", "REDACTED", "TEST_TOKEN")


def run_git(args):
    proc = subprocess.run(
        ["git", "-C", str(repo_root), *args],
        capture_output=True,
        check=True,
    )
    return proc.stdout


def list_files():
    if mode == "staged":
        out = run_git(["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"])
    else:
        out = run_git(["ls-files", "--cached", "--others", "--exclude-standard", "-z"])
    return [p.decode("utf-8", errors="surrogateescape") for p in out.split(b"\x00") if p]


def read_blob(rel_path: str) -> bytes:
    if mode == "staged":
        return run_git(["show", f":{rel_path}"])
    full = repo_root / rel_path
    if not full.is_file() or full.is_symlink():
        return b""
    return full.read_bytes()


def is_binary(data: bytes) -> bool:
    return b"\x00" in data[:8192]


def check_forbidden_path(rel_path: str, violations: list):
    if rel_path.endswith(".env.example"):
        return
    for rule, pattern in FORBIDDEN_PATH_PATTERNS:
        if pattern.search(rel_path):
            violations.append((rel_path, 0, rule, "forbidden path tracked or staged"))


def scan_text(rel_path: str, text: str, violations: list):
    for lineno, line in enumerate(text.splitlines(), start=1):
        for rule, pattern in SECRET_PATTERNS:
            for m in pattern.finditer(line):
                matched = m.group(0)
                if rule == "bearer-token" and any(h in matched.upper() for h in PLACEHOLDER_BEARER_HINTS):
                    continue
                violations.append((rel_path, lineno, rule, "potential secret or credential detected"))

        for m in TAILSCALE_IP_RE.finditer(line):
            if m.group(0) == CIDR_NET_ADDR and line[m.end() : m.end() + 3] == "/10":
                continue
            violations.append((rel_path, lineno, "tailscale-cgnat-ip", "private CGNAT IP detected"))

        for rule, pattern in ABS_HOME_PATH_PATTERNS:
            if pattern.search(line):
                violations.append((rel_path, lineno, rule, "hardcoded local home path detected"))

        if LOCAL_EMAIL_RE.search(line):
            violations.append((rel_path, lineno, "local-placeholder-email", "local placeholder email detected"))

        for m in GENERIC_EMAIL_RE.finditer(line):
            domain = m.group(1).lower()
            if domain not in ALLOWED_EMAIL_DOMAINS:
                violations.append((rel_path, lineno, "personal-email", f"non-allowlisted email domain: {domain}"))


files = list_files()
violations = []

for rel_path in files:
    check_forbidden_path(rel_path, violations)
    data = read_blob(rel_path)
    if not data or is_binary(data):
        continue
    text = data.decode("utf-8", errors="replace")
    scan_text(rel_path, text, violations)

if violations:
    print(f"[privacy-scan] FAILED ({mode}): {len(violations)} violation(s) found:", file=sys.stderr)
    for path, lineno, rule, msg in violations:
        loc = f"{path}:{lineno}" if lineno > 0 else path
        print(f"  - [{rule}] {loc}: {msg}", file=sys.stderr)
    sys.exit(1)

print(f"[privacy-scan] OK ({mode}): scanned {len(files)} file(s), 0 violations.")
PYEOF
