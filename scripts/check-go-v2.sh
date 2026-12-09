#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
GO_DIR="${REPO_ROOT}/go"

GO_BIN="${GO_BIN:-${HOME}/.local/toolchains/go/bin/go}"
if [[ ! -x "${GO_BIN}" ]]; then
  GO_BIN="$(command -v go || true)"
fi
if [[ -z "${GO_BIN}" || ! -x "${GO_BIN}" ]]; then
  echo "error: go binary not found" >&2
  exit 1
fi

export CGO_ENABLED=0

python3 - "${GO_DIR}" <<'PY'
import pathlib
import sys

go_dir = pathlib.Path(sys.argv[1])
allowed_prefixes = (
    "//go:",
    "// INVARIANT:",
    "// SAFETY:",
    "// SLICE-SAFE:",
    "// SPDX-License-Identifier:",
)
max_file_sloc = 500
max_total_prod_sloc = 14000


def scan_go_file(text: str):
    n = len(text)
    i = 0
    line = 1
    code_lines = set()
    comments = []
    tokens = []

    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch in " \t\r":
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            start = i
            start_line = line
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            comments.append((start_line, "line", text[start:i]))
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            start = i
            start_line = line
            i += 2
            while i + 1 < n and not (text[i] == "*" and text[i + 1] == "/"):
                if text[i] == "\n":
                    line += 1
                i += 1
            i = min(n, i + 2)
            comments.append((start_line, "block", text[start:i]))
            continue
        if ch == '"':
            start = i
            start_line = line
            code_lines.add(line)
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                i += 1
            tokens.append((start_line, "str", text[start:i]))
            continue
        if ch == "`":
            start = i
            start_line = line
            code_lines.add(line)
            i += 1
            while i < n and text[i] != "`":
                if text[i] == "\n":
                    code_lines.add(line)
                    line += 1
                i += 1
            code_lines.add(line)
            if i < n:
                i += 1
            tokens.append((start_line, "str", text[start:i]))
            continue
        if ch == "'":
            code_lines.add(line)
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    i += 2
                    continue
                if text[i] == "'":
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                i += 1
            tokens.append((line, "rune", ""))
            continue

        code_lines.add(line)
        if ch.isalpha() or ch == "_":
            start = i
            while i < n and (text[i].isalnum() or text[i] == "_"):
                i += 1
            tokens.append((line, "ident", text[start:i]))
            continue
        tokens.append((line, "punct", ch))
        i += 1

    return len(code_lines), comments, tokens


def find_unsafe_imports(tokens):
    hits = []
    idx = 0
    total = len(tokens)
    while idx < total:
        ln, kind, val = tokens[idx]
        if kind == "ident" and val == "import":
            nxt = idx + 1
            if nxt < total and tokens[nxt][1] == "punct" and tokens[nxt][2] == "(":
                nxt += 1
                while nxt < total and not (tokens[nxt][1] == "punct" and tokens[nxt][2] == ")"):
                    if tokens[nxt][1] == "str" and tokens[nxt][2] in ('"unsafe"', "`unsafe`"):
                        hits.append(tokens[nxt][0])
                    nxt += 1
                idx = nxt + 1
                continue
            if nxt < total and tokens[nxt][1] == "str":
                if tokens[nxt][2] in ('"unsafe"', "`unsafe`"):
                    hits.append(tokens[nxt][0])
                idx = nxt + 1
                continue
            if nxt + 1 < total and tokens[nxt + 1][1] == "str":
                if tokens[nxt + 1][2] in ('"unsafe"', "`unsafe`"):
                    hits.append(tokens[nxt + 1][0])
                idx = nxt + 2
                continue
        idx += 1
    return hits


violations = []
rows = []
total_prod_sloc = 0
max_seen_prod_sloc = 0

go_files = sorted(go_dir.rglob("*.go"))
for path in go_files:
    rel = path.relative_to(go_dir).as_posix()
    is_test = path.name.endswith("_test.go")
    text = path.read_text(encoding="utf-8")
    sloc, comments, tokens = scan_go_file(text)

    for ln in find_unsafe_imports(tokens):
        violations.append(f'{rel}:{ln}: forbidden "unsafe" import')

    if not is_test:
        for ln, ckind, ctext in comments:
            if ckind == "block":
                violations.append(f"{rel}:{ln}: forbidden block comment in production Go file")
            elif not ctext.startswith(allowed_prefixes):
                violations.append(f"{rel}:{ln}: forbidden prose comment in production Go file")
        if sloc > max_file_sloc:
            violations.append(f"{rel}: {sloc} SLOC exceeds per-file limit {max_file_sloc}")
        total_prod_sloc += sloc
        if sloc > max_seen_prod_sloc:
            max_seen_prod_sloc = sloc

    rows.append((rel, "test" if is_test else "prod", sloc))

if total_prod_sloc > max_total_prod_sloc:
    violations.append(
        f"total production SLOC {total_prod_sloc} exceeds limit {max_total_prod_sloc}"
    )

go_mod_text = (go_dir / "go.mod").read_text(encoding="utf-8")
for ln, raw in enumerate(go_mod_text.splitlines(), start=1):
    stripped = raw.strip()
    if stripped.startswith("require ") or stripped == "require (" or stripped == "require(":
        violations.append(f"go.mod:{ln}: external dependency forbidden in pure-Go stdlib-only module")

for required_pkg in ("internal/kguard", "internal/flywheel", "cmd/animus-v2"):
    if not (go_dir / required_pkg).is_dir():
        violations.append(f"{required_pkg}: required Go v2 kernel package missing")

import re

cockpit_dir = go_dir / "internal/flywheel/cockpit"
cockpit_files = ("index.html", "cockpit.css", "cockpit.js")
cockpit_total_bytes = 0
for fname in cockpit_files:
    fpath = cockpit_dir / fname
    if not fpath.is_file():
        violations.append(f"internal/flywheel/cockpit/{fname}: required embedded cockpit asset missing")
        continue
    raw = fpath.read_bytes()
    cockpit_total_bytes += len(raw)
    ctext = raw.decode("utf-8")
    if re.search(r"https?://", ctext, re.IGNORECASE):
        violations.append(f"internal/flywheel/cockpit/{fname}: forbidden external http/https URL in zero-CDN cockpit asset")
    if fname in ("index.html", "cockpit.js") and re.search(r"(?<![A-Za-z0-9_-])style\s*=", ctext, re.IGNORECASE):
        violations.append(f"internal/flywheel/cockpit/{fname}: forbidden inline style= attribute")
    if fname == "cockpit.css" and "!important" in ctext:
        violations.append("internal/flywheel/cockpit/cockpit.css: forbidden !important declaration")
    if fname == "cockpit.js" and re.search(r"\b(innerHTML|outerHTML|insertAdjacentHTML)\b", ctext):
        violations.append("internal/flywheel/cockpit/cockpit.js: forbidden HTML injection sink")

if cockpit_total_bytes > 40960:
    violations.append(f"internal/flywheel/cockpit: total asset payload {cockpit_total_bytes} bytes exceeds 40960 byte ceiling")

server_go = go_dir / "internal/flywheel/server.go"
if server_go.is_file():
    stext = server_go.read_text(encoding="utf-8")
    if "default-src 'self'" not in stext:
        violations.append("internal/flywheel/server.go: missing strict Content-Security-Policy default-src 'self'")
else:
    violations.append("internal/flywheel/server.go: required cockpit server file missing")

print("Go v2 SLOC Summary")
print(f"{'FILE':<60} {'KIND':<6} {'SLOC':>6}")
print("-" * 74)
for rel, kind, sloc in rows:
    print(f"{rel:<60} {kind:<6} {sloc:>6}")
print("-" * 74)
print(
    f"Production files: {sum(1 for _, k, _ in rows if k == 'prod')} | "
    f"Max file SLOC: {max_seen_prod_sloc}/{max_file_sloc} | "
    f"Total prod SLOC: {total_prod_sloc}/{max_total_prod_sloc}"
)

if violations:
    for item in violations:
        print(f"ERROR: {item}", file=sys.stderr)
    sys.exit(1)
PY

cd "${GO_DIR}"
"${GO_BIN}" vet ./...
"${GO_BIN}" build ./...
CGO_ENABLED=0 "${GO_BIN}" build -o /dev/null ./cmd/animus-v2
CGO_ENABLED=1 "${GO_BIN}" test -race -count=1 ./...
