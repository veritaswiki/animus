#!/usr/bin/env bash
# ==============================================================================
# Animus Enforceable Architecture Gate (scripts/arch-check.sh)
#
# Machine-enforced architectural invariants across Rust, Go Desktop, and Web/CF:
#   [1] Rust Crate Dependency DAG & animus-hook <2ms Zero-Async Red Line
#   [2] Cargo Workspace Dependency Governance (no ../animus-, shared -> workspace=true)
#   [3] Rust Production Code Hygiene (0 .unwrap()/.expect(), 0 --agent construction)
#   [4] Desktop Go Architecture (0 CGO, ui.Hex only in theme.go, 0 go func in pure views,
#       0 static "fence-card" key, strict Desktop package DAG)
#   [5] Web & GenUI Security/Design (0 allow-same-origin in Tier 2, 0 inline style=,
#       fail-closed crypto.ts env guard, 0 account_id in tracked wrangler.jsonc)
#   [6] Cross-Language Golden Contract SSOT (5 fixtures + Rust/Go/TS test suites)
#   [7] Product Version Single Source of Truth (Cargo.toml == Go/MyGo/Web manifests)
#   [8] Anti-God-File Production Line Limit (<= 750 LOC default + monotonic ratchet)
#   [9] Rust Memory Safety (#![forbid(unsafe_code)] on all crates/bins, 0 unsafe blocks/fns)
#  [10] OpenAPI 3.1 & JSON Schema Contract Validation (contracts/openapi & contracts/schemas)
#  [11] GitHub Actions Supply-Chain 40-Hex Commit SHA Pinning (.github/workflows/*.yml)
#  [12] Rust L1 Security Ratchet (scripts/check-rust-l1.sh crates: 0 error(s))
#
# Dependencies: bash, python3 (>=3.8), cargo (no external pip/npm packages).
# ==============================================================================
set -euo pipefail

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)
      echo "Usage: $0"
      echo "Runs all 12 enforceable Animus architecture gates. Exits non-zero on any violation."
      exit 0
      ;;
    *)
      echo "[arch-check] Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

for tool in python3 cargo; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "[arch-check] ERROR: required tool '${tool}' not found in PATH." >&2
    exit 2
  fi
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

python3 - "${REPO_ROOT}" <<'PYEOF'
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

try:
    import tomllib  # Python 3.11+
except ImportError:  # pragma: no cover
    tomllib = None

REPO_ROOT = Path(sys.argv[1]).resolve()


# ---------------------------------------------------------------------------
# Utility helpers
# ---------------------------------------------------------------------------

def rel(path: Path) -> str:
    return path.resolve().relative_to(REPO_ROOT).as_posix()


def run_cmd(args: list[str], cwd: Path = REPO_ROOT) -> str:
    proc = subprocess.run(
        args,
        cwd=str(cwd),
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"command failed ({proc.returncode}): {' '.join(args)}\n{proc.stderr.strip()}"
        )
    return proc.stdout


def parse_toml_text(text: str) -> dict:
    if tomllib is not None:
        return tomllib.loads(text)
    # Minimal fallback parser for Cargo.toml tables & string/bool keys on Python < 3.11
    root: dict = {}
    cur_path: list[str] = []
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        m_sec = re.match(r"^\[([^\[\]]+)\]$", line)
        if m_sec:
            cur_path = [p.strip() for p in m_sec.group(1).split(".")]
            node = root
            for part in cur_path:
                node = node.setdefault(part, {})
            continue
        m_kv = re.match(r"^([A-Za-z0-9_.-]+)\s*=\s*(.+)$", line)
        if m_kv:
            k, v = m_kv.group(1), m_kv.group(2).strip()
            node = root
            for part in cur_path:
                node = node.setdefault(part, {})
            if "." in k:
                sub_parts = k.split(".")
                for sp in sub_parts[:-1]:
                    node = node.setdefault(sp, {})
                k = sub_parts[-1]
            if v.startswith("{") and v.endswith("}"):
                tbl = {}
                for item in re.finditer(r"([A-Za-z0-9_-]+)\s*=\s*(true|false|\"[^\"]*\")", v):
                    ik, iv = item.group(1), item.group(2)
                    tbl[ik] = True if iv == "true" else (False if iv == "false" else iv.strip('"'))
                node[k] = tbl
            elif v.startswith('"') and v.endswith('"'):
                node[k] = v[1:-1]
            elif v == "true":
                node[k] = True
            elif v == "false":
                node[k] = False
            else:
                node[k] = v
    return root


def extract_rust_prod_lines(text: str) -> list[tuple[int, str]]:
    """
    Returns (1-based line_no, raw_line) for all Rust production code,
    excluding any item annotated with #[cfg(test)] or #[cfg(all(test, ...))].
    Handles strings, raw strings, char literals, and nested block comments so
    braces inside literals/comments never desynchronize brace depth.
    """
    lines = text.splitlines()
    n = len(lines)
    # Identify lines belonging to #[cfg(test)] items by scanning tokens cleanly.
    skip_lines: set[int] = set()
    i = 0
    while i < n:
        stripped = lines[i].strip()
        if re.match(r"^#\s*\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b)", stripped):
            skip_lines.add(i)
            i += 1
            # Consume any stacked attributes (#[allow(...)], #[derive(...)], etc.)
            while i < n and (
                lines[i].strip() == ""
                or lines[i].strip().startswith("//")
                or lines[i].strip().startswith("#[")
            ):
                skip_lines.add(i)
                i += 1
            # Now consume the annotated item until matching '}' or terminating ';'
            depth = 0
            saw_brace = False
            in_block_comment = 0
            in_str = False
            in_raw_hashes = -1
            while i < n:
                line = lines[i]
                skip_lines.add(i)
                j = 0
                L = len(line)
                while j < L:
                    ch = line[j]
                    nxt = line[j + 1] if j + 1 < L else ""
                    if in_block_comment > 0:
                        if ch == "/" and nxt == "*":
                            in_block_comment += 1
                            j += 2
                            continue
                        if ch == "*" and nxt == "/":
                            in_block_comment -= 1
                            j += 2
                            continue
                        j += 1
                        continue
                    if in_raw_hashes >= 0:
                        if ch == '"' and line[j + 1 : j + 1 + in_raw_hashes] == "#" * in_raw_hashes:
                            j += 1 + in_raw_hashes
                            in_raw_hashes = -1
                            continue
                        j += 1
                        continue
                    if in_str:
                        if ch == "\\":
                            j += 2
                            continue
                        if ch == '"':
                            in_str = False
                        j += 1
                        continue
                    if ch == "/" and nxt == "/":
                        break
                    if ch == "/" and nxt == "*":
                        in_block_comment += 1
                        j += 2
                        continue
                    if ch == "r" and (nxt == '"' or nxt == "#"):
                        k = j + 1
                        while k < L and line[k] == "#":
                            k += 1
                        if k < L and line[k] == '"':
                            in_raw_hashes = k - (j + 1)
                            j = k + 1
                            continue
                    if ch == '"':
                        in_str = True
                        j += 1
                        continue
                    if ch == "'" and j + 2 < L:
                        # Char literal like '{' or '\n' (avoid lifetimes like 'a)
                        if line[j + 1] == "\\" and j + 3 < L and line[j + 3] == "'":
                            j += 4
                            continue
                        if line[j + 1] != "'" and line[j + 2] == "'":
                            j += 3
                            continue
                    if ch == "{":
                        depth += 1
                        saw_brace = True
                    elif ch == "}":
                        depth -= 1
                    elif ch == ";" and not saw_brace:
                        i += 1
                        saw_brace = False
                        depth = -1
                        break
                    j += 1
                if depth == -1 and not saw_brace:
                    break
                i += 1
                if saw_brace and depth <= 0:
                    break
            continue
        i += 1

    return [(idx + 1, lines[idx]) for idx in range(n) if idx not in skip_lines]


def strip_c_like_comments_line_preserving(text: str) -> list[tuple[int, str]]:
    """
    Strips // and /* ... */ comments while preserving string literals and 1-based line numbers.
    """
    out_chars: list[str] = []
    i = 0
    n = len(text)
    in_str: str | None = None
    in_line_comment = False
    in_block_comment = False
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if in_line_comment:
            if ch == "\n":
                in_line_comment = False
                out_chars.append("\n")
            i += 1
            continue
        if in_block_comment:
            if ch == "*" and nxt == "/":
                in_block_comment = False
                i += 2
                continue
            if ch == "\n":
                out_chars.append("\n")
            i += 1
            continue
        if in_str is not None:
            out_chars.append(ch)
            if ch == "\\" and in_str != "`" and i + 1 < n:
                out_chars.append(nxt)
                i += 2
                continue
            if ch == in_str:
                in_str = None
            i += 1
            continue
        if ch == "/" and nxt == "/":
            in_line_comment = True
            i += 2
            continue
        if ch == "/" and nxt == "*":
            in_block_comment = True
            i += 2
            continue
        if ch in ('"', "'", "`"):
            in_str = ch
            out_chars.append(ch)
            i += 1
            continue
        out_chars.append(ch)
        i += 1
    return list(enumerate("".join(out_chars).splitlines(), start=1))


def strip_rust_comments_and_strings(line: str) -> str:
    """Strips // comments and string literals from a single Rust line for token checks."""
    out: list[str] = []
    i = 0
    n = len(line)
    in_str = False
    while i < n:
        ch = line[i]
        nxt = line[i + 1] if i + 1 < n else ""
        if in_str:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and nxt == "/":
            break
        if ch == '"':
            in_str = True
            out.append('""')
            i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


# ---------------------------------------------------------------------------
# Gate 1: Rust Crate Dependency DAG & animus-hook Cold-Start Red Line
# ---------------------------------------------------------------------------

def gate_1_rust_dag() -> list[str]:
    violations: list[str] = []
    meta = json.loads(run_cmd(["cargo", "metadata", "--no-deps", "--format-version", "1"]))

    allowed_internal = {
        "animus-protocol": set(),
        "animus-core": {"animus-protocol"},
        "animus-acp": {"animus-protocol", "animus-core"},
        "animus-hook": {"animus-protocol"},
        "animus-cli": {"animus-protocol", "animus-core", "animus-daemon"},
        "animus-daemon": {"animus-protocol", "animus-core", "animus-acp"},
        "animus-ui-gpui": {"animus-protocol"},
    }
    forbidden_protocol_deps = {
        "tokio", "axum", "reqwest", "hyper", "rustls", "openssl", "ed25519-dalek",
    }

    ws_names = {pkg["name"] for pkg in meta["packages"]}
    graph: dict[str, set[str]] = {name: set() for name in ws_names}

    for pkg in meta["packages"]:
        name = pkg["name"]
        manifest_rel = rel(Path(pkg["manifest_path"]))
        if name not in allowed_internal:
            violations.append(
                f"{manifest_rel}:1: unknown workspace crate '{name}' missing from DAG allowlist"
            )
            continue

        for dep in pkg["dependencies"]:
            # Enforce on normal (and build) runtime dependencies; dev-dependencies are test-only.
            if dep.get("kind") == "dev":
                continue
            dep_name = dep["name"]
            if dep_name in ws_names:
                graph[name].add(dep_name)
                if name == "animus-daemon" and dep_name == "animus-hook":
                    violations.append(
                        f"{manifest_rel}: forbidden inverted dependency animus-daemon -> animus-hook"
                    )
                elif dep_name not in allowed_internal[name]:
                    violations.append(
                        f"{manifest_rel}: forbidden internal edge '{name}' -> '{dep_name}' "
                        f"(allowed: {sorted(allowed_internal[name])})"
                    )
            if name == "animus-protocol" and dep_name in forbidden_protocol_deps:
                violations.append(
                    f"{manifest_rel}: animus-protocol must not depend on heavy runtime crate '{dep_name}'"
                )

    # 3-color DFS cycle detection across internal crate graph
    state: dict[str, int] = {node: 0 for node in graph}
    stack: list[str] = []

    def dfs(u: str) -> None:
        state[u] = 1
        stack.append(u)
        for v in sorted(graph.get(u, ())):
            if state.get(v, 0) == 1:
                cycle = " -> ".join(stack[stack.index(v) :] + [v])
                violations.append(f"Cargo.toml: cyclic internal crate dependency detected: {cycle}")
            elif state.get(v, 0) == 0:
                dfs(v)
        stack.pop()
        state[u] = 2

    for node in sorted(graph):
        if state[node] == 0:
            dfs(node)

    # animus-hook transitive dependency red line (<2ms cold-start guarantee)
    tree_out = run_cmd(["cargo", "tree", "-p", "animus-hook", "--edges", "normal", "--locked"])
    forbidden_hook_re = re.compile(
        r"^(?:tokio|axum|reqwest|hyper|rustls|openssl|ed25519)(?:$|[-_])", re.IGNORECASE
    )
    for idx, line in enumerate(tree_out.splitlines(), start=1):
        # Strip tree drawing characters to isolate crate name token
        cleaned = re.sub(r"^[\s│├└─|`+\\-]+", "", line).strip()
        if not cleaned:
            continue
        crate_token = cleaned.split()[0]
        if forbidden_hook_re.match(crate_token):
            violations.append(
                f"crates/animus-hook/Cargo.toml: forbidden transitive dependency '{crate_token}' "
                f"in cargo tree (line {idx}: {cleaned})"
            )

    return violations


# ---------------------------------------------------------------------------
# Gate 2: Cargo Workspace Dependency Governance
# ---------------------------------------------------------------------------

def gate_2_workspace_deps() -> list[str]:
    violations: list[str] = []
    root_toml = REPO_ROOT / "Cargo.toml"
    root_data = parse_toml_text(root_toml.read_text(encoding="utf-8"))
    ws_deps = set(root_data.get("workspace", {}).get("dependencies", {}).keys())

    # Map third-party dep -> list of (rel_path, lineno, uses_workspace)
    third_party_usage: dict[str, list[tuple[str, int, bool]]] = defaultdict(list)

    for manifest in sorted((REPO_ROOT / "crates").glob("*/Cargo.toml")):
        m_rel = rel(manifest)
        text = manifest.read_text(encoding="utf-8")
        lines = text.splitlines()

        # Check raw lines for hardcoded ../animus- or ../ relative path bypasses
        for ln, raw in enumerate(lines, start=1):
            code = raw.split("#", 1)[0]
            if "../animus-" in code or re.search(r'path\s*=\s*"\.\./', code):
                violations.append(
                    f"{m_rel}:{ln}: hardcoded relative crate path bypasses [workspace.dependencies]: {raw.strip()}"
                )

        # Locate line numbers per section/key for precise diagnostics
        dep_lines: dict[tuple[str, str], int] = {}
        cur_sec = ""
        for ln, raw in enumerate(lines, start=1):
            code = raw.split("#", 1)[0].strip()
            m_sec = re.match(r"^\[([^\[\]]+)\]$", code)
            if m_sec:
                cur_sec = m_sec.group(1).strip()
                continue
            m_kv = re.match(r"^([A-Za-z0-9_-]+)(?:\.workspace)?\s*=", code)
            if m_kv and cur_sec in ("dependencies", "dev-dependencies", "build-dependencies"):
                dep_lines[(cur_sec, m_kv.group(1))] = ln

        data = parse_toml_text(text)
        for sec in ("dependencies", "dev-dependencies", "build-dependencies"):
            for dep, spec in data.get(sec, {}).items():
                ln = dep_lines.get((sec, dep), 1)
                uses_ws = isinstance(spec, dict) and spec.get("workspace") is True
                if dep in ws_deps and not uses_ws:
                    violations.append(
                        f"{m_rel}:{ln}: dependency '{dep}' is declared in [workspace.dependencies] "
                        f"and must use `workspace = true`"
                    )
                if not dep.startswith("animus-"):
                    third_party_usage[dep].append((m_rel, ln, uses_ws))

    # Any third-party crate shared by >= 2 workspace crates must be centralized in [workspace.dependencies]
    for dep, entries in sorted(third_party_usage.items()):
        crates_using = {path for path, _, _ in entries}
        if len(crates_using) >= 2:
            for path, ln, uses_ws in entries:
                if not uses_ws:
                    violations.append(
                        f"{path}:{ln}: shared third-party dependency '{dep}' (used in {len(crates_using)} crates) "
                        f"must use `[workspace.dependencies]` (`workspace = true`)"
                    )

    return violations


# ---------------------------------------------------------------------------
# Gate 3: Rust Production Code Hygiene
# ---------------------------------------------------------------------------

def gate_3_rust_hygiene() -> list[str]:
    violations: list[str] = []

    # Explicit allowlist of guardrail/diagnostic files permitted to mention "--agent"
    # strictly in rejection checks or error strings (never assembling CLI args).
    agent_guard_allowlist = {
        "crates/animus-protocol/src/security.rs",
        "crates/animus-protocol/src/config.rs",
        "crates/animus-protocol/src/error.rs",
        "crates/animus-acp/src/config.rs",
        "crates/animus-acp/src/error.rs",
        "crates/animus-core/src/gene_store.rs",
        "crates/animus-cli/src/cmd/doctor.rs",
    }
    unwrap_re = re.compile(r"\.(?:unwrap|expect)\s*\(")
    agent_assembly_re = re.compile(
        r"(?:\.arg|\.args|\.push|vec!)\s*[\(\[].*--agent", re.IGNORECASE
    )

    for rs_file in sorted((REPO_ROOT / "crates").rglob("src/**/*.rs")):
        f_rel = rel(rs_file)
        text = rs_file.read_text(encoding="utf-8")
        prod_lines = extract_rust_prod_lines(text)
        in_block_comment = False

        for ln, raw in prod_lines:
            # Track multi-line /* ... */ comments across production lines
            line = raw
            if in_block_comment:
                if "*/" in line:
                    line = line.split("*/", 1)[1]
                    in_block_comment = False
                else:
                    continue
            while "/*" in line:
                before, rest = line.split("/*", 1)
                if "*/" in rest:
                    line = before + " " + rest.split("*/", 1)[1]
                else:
                    line = before
                    in_block_comment = True
                    break

            code_no_comments = line.split("//", 1)[0]
            code_no_strings = strip_rust_comments_and_strings(code_no_comments)

            if unwrap_re.search(code_no_strings):
                violations.append(
                    f"{f_rel}:{ln}: forbidden .unwrap()/.expect() in Rust production code: {raw.strip()}"
                )

            if "--agent" in code_no_comments:
                if agent_assembly_re.search(code_no_comments):
                    violations.append(
                        f"{f_rel}:{ln}: forbidden '--agent' CLI argument assembly: {raw.strip()}"
                    )
                elif f_rel not in agent_guard_allowlist:
                    violations.append(
                        f"{f_rel}:{ln}: unexpected '--agent' reference outside guard allowlist: {raw.strip()}"
                    )

    return violations


# ---------------------------------------------------------------------------
# Gate 4: Desktop Go Architecture & Purity
# ---------------------------------------------------------------------------

def gate_4_desktop_go() -> list[str]:
    violations: list[str] = []
    desktop_dir = REPO_ROOT / "desktop"
    pure_view_files = {
        "desktop/internal/uiapp/rail.go",
        "desktop/internal/uiapp/canvas.go",
        "desktop/internal/uiapp/activity_view.go",
        "desktop/internal/uiapp/composer_view.go",
        "desktop/internal/uiapp/cards.go",
        "desktop/internal/uiapp/components.go",
        "desktop/internal/uiapp/icons.go",
        "desktop/internal/uiapp/inspector.go",
        "desktop/internal/uiapp/inspector_changes.go",
        "desktop/internal/uiapp/inspector_field.go",
        "desktop/internal/uiapp/inspector_approvals.go",
        "desktop/internal/uiapp/settings_view.go",
        "desktop/internal/uiapp/command_palette.go",
        "desktop/internal/uiapp/theme.go",
    }
    allowed_desktop_dag = {
        "internal/channel": set(),
        "internal/i18n": set(),
        "internal/protocol": {"internal/channel"},
        "internal/updater": {"internal/channel"},
        "internal/widget": {"internal/protocol"},
        "internal/daemon": {"internal/channel", "internal/protocol"},
        "internal/uiapp": {
            "internal/channel",
            "internal/i18n",
            "internal/protocol",
            "internal/daemon",
            "internal/updater",
            "internal/widget",
        },
        "assets": set(),
        "cmd/animus-desktop": {
            "assets",
            "internal/channel",
            "internal/i18n",
            "internal/protocol",
            "internal/daemon",
            "internal/updater",
            "internal/widget",
            "internal/uiapp",
        },
    }
    mod_prefix = "github.com/veritaswiki/animus/desktop/"

    for go_file in sorted(desktop_dir.rglob("*.go")):
        f_rel = rel(go_file)
        text = go_file.read_text(encoding="utf-8")
        raw_lines = text.splitlines()
        code_lines = strip_c_like_comments_line_preserving(text)
        pkg_rel = go_file.parent.relative_to(desktop_dir).as_posix()

        # Check raw lines for // #cgo directives
        for ln, raw in enumerate(raw_lines, start=1):
            if re.search(r"//\s*#cgo\b", raw):
                violations.append(f"{f_rel}:{ln}: forbidden CGO directive: {raw.strip()}")

        in_import_block = False
        for ln, code in code_lines:
            s = code.strip()
            if re.match(r'^import\s+"C"\b', s):
                violations.append(f'{f_rel}:{ln}: forbidden import "C" (CGO_ENABLED=0 invariant)')
            if re.match(r"^import\s*\(", s):
                in_import_block = True
            elif in_import_block:
                if s.startswith(")"):
                    in_import_block = False
                elif re.match(r'^(?:[A-Za-z0-9_.]+\s+)?"C"$', s):
                    violations.append(f'{f_rel}:{ln}: forbidden import "C" (CGO_ENABLED=0 invariant)')

            # ui.Hex( only permitted in desktop/internal/uiapp/theme.go
            if f_rel.startswith("desktop/internal/uiapp/") and f_rel != "desktop/internal/uiapp/theme.go":
                if "ui.Hex(" in code:
                    violations.append(
                        f"{f_rel}:{ln}: ui.Hex(...) is only permitted in desktop/internal/uiapp/theme.go"
                    )

            # Pure view files must never spawn goroutines
            if f_rel in pure_view_files and re.search(r"\bgo\s+func\s*\(", code):
                violations.append(
                    f"{f_rel}:{ln}: forbidden 'go func(' inside pure view file {f_rel}"
                )

            # Zero static "fence-card" key collision
            if f_rel.startswith("desktop/internal/uiapp/") and '"fence-card"' in code:
                violations.append(
                    f'{f_rel}:{ln}: forbidden static key "fence-card" (causes duplicate fence key collision)'
                )

            # Enforce Desktop internal Go package DAG (non-test files)
            if not go_file.name.endswith("_test.go") and pkg_rel in allowed_desktop_dag:
                for m in re.finditer(r'"(' + re.escape(mod_prefix) + r'[^"]+)"', code):
                    target_pkg = m.group(1)[len(mod_prefix) :]
                    if target_pkg not in allowed_desktop_dag[pkg_rel]:
                        violations.append(
                            f"{f_rel}:{ln}: forbidden Desktop Go import '{pkg_rel}' -> '{target_pkg}' "
                            f"(allowed: {sorted(allowed_desktop_dag[pkg_rel])})"
                        )

    return violations


# ---------------------------------------------------------------------------
# Gate 5: Web & GenUI Security & Design Invariants
# ---------------------------------------------------------------------------

def gate_5_web_security() -> list[str]:
    violations: list[str] = []

    # 5a. Tier 2 iframe must NEVER allow-same-origin in web/app runtime code
    for pattern in ("web/app/src/**/*.ts", "web/app/public/**/*.js", "web/app/public/**/*.html"):
        for path in sorted(REPO_ROOT.glob(pattern)):
            f_rel = rel(path)
            text = path.read_text(encoding="utf-8")
            if path.suffix == ".html":
                # Strip HTML comments while preserving line count
                cleaned = re.sub(
                    r"<!--.*?-->",
                    lambda m: "\n" * m.group(0).count("\n"),
                    text,
                    flags=re.DOTALL,
                )
                lines = list(enumerate(cleaned.splitlines(), start=1))
            else:
                lines = strip_c_like_comments_line_preserving(text)
            for ln, code in lines:
                if "allow-same-origin" in code:
                    violations.append(
                        f"{f_rel}:{ln}: forbidden 'allow-same-origin' in web/app runtime code: {code.strip()}"
                    )

    # Also verify web/shared/genui-policy.js sandbox constant never grants allow-same-origin
    policy_path = REPO_ROOT / "web/shared/genui-policy.js"
    if policy_path.is_file():
        for ln, code in strip_c_like_comments_line_preserving(policy_path.read_text(encoding="utf-8")):
            if "TIER2_IFRAME_SANDBOX" in code and "allow-same-origin" in code:
                violations.append(
                    f"web/shared/genui-policy.js:{ln}: TIER2_IFRAME_SANDBOX must never include allow-same-origin"
                )

    # 5b. Zero inline style= in web/app/public/index.html & web/docs/src/pages.mjs
    inline_style_re = re.compile(r"(?<![A-Za-z0-9_-])style\s*=", re.IGNORECASE)
    for target in ("web/app/public/index.html", "web/docs/src/pages.mjs"):
        p = REPO_ROOT / target
        if not p.is_file():
            violations.append(f"{target}:1: required file missing")
            continue
        text = p.read_text(encoding="utf-8")
        if p.suffix == ".html":
            cleaned = re.sub(
                r"<!--.*?-->",
                lambda m: "\n" * m.group(0).count("\n"),
                text,
                flags=re.DOTALL,
            )
            lines = list(enumerate(cleaned.splitlines(), start=1))
        else:
            lines = strip_c_like_comments_line_preserving(text)
        for ln, code in lines:
            if inline_style_re.search(code):
                violations.append(
                    f"{target}:{ln}: forbidden inline 'style=' attribute (violates strict CSP): {code.strip()}"
                )

    # 5c. Fail-closed crypto.ts (and Worker) environment detection
    crypto_path = REPO_ROOT / "web/app/src/worker/security/crypto.ts"
    if not crypto_path.is_file():
        violations.append("web/app/src/worker/security/crypto.ts:1: required file missing")
    else:
        crypto_text = crypto_path.read_text(encoding="utf-8")
        if "isUnsafeDevNoAuthEnabled" not in crypto_text and "isProductionEnv" not in crypto_text:
            violations.append(
                "web/app/src/worker/security/crypto.ts:1: must delegate environment detection to security/env.ts"
            )

    bare_env_prod_re = re.compile(r"""ENVIRONMENT\s*[!=]==?\s*["']production["']""", re.IGNORECASE)
    for ts_file in sorted((REPO_ROOT / "web/app/src/worker").rglob("*.ts")):
        f_rel = rel(ts_file)
        if f_rel == "web/app/src/worker/security/env.ts":
            continue
        for ln, code in strip_c_like_comments_line_preserving(ts_file.read_text(encoding="utf-8")):
            if bare_env_prod_re.search(code):
                violations.append(
                    f"{f_rel}:{ln}: forbidden fail-open/bare ENVIRONMENT production check; use security/env.ts: {code.strip()}"
                )

    # 5d. Zero account_id / zone_id / routes / cloudflareaccess in tracked wrangler.jsonc
    tracked_out = run_cmd(["git", "ls-files", "*wrangler.jsonc"])
    wrangler_files = [REPO_ROOT / line for line in tracked_out.splitlines() if line.strip()]
    if not wrangler_files:
        violations.append("wrangler.jsonc:1: no tracked wrangler.jsonc files found")
    for wf in wrangler_files:
        f_rel = rel(wf)
        for ln, code in strip_c_like_comments_line_preserving(wf.read_text(encoding="utf-8")):
            for key_re, label in (
                (r'"account_id"\s*:', "account_id"),
                (r'"zone_id"\s*:', "zone_id"),
                (r'"routes"\s*:', "routes"),
                (r"\.cloudflareaccess\.com", ".cloudflareaccess.com"),
            ):
                if re.search(key_re, code, re.IGNORECASE):
                    violations.append(
                        f"{f_rel}:{ln}: forbidden personal Cloudflare binding '{label}' in tracked wrangler.jsonc"
                    )

    return violations


# ---------------------------------------------------------------------------
# Gate 6: Cross-Language Golden Contract SSOT Completeness
# ---------------------------------------------------------------------------

def gate_6_golden_contracts() -> list[str]:
    violations: list[str] = []
    required_fixtures = [
        "channel-specs.json",
        "genui-cards.json",
        "a2a-v1.json",
        "daemon-api.json",
        "approval-attestation-vector.json",
    ]
    golden_dir = REPO_ROOT / "contracts/golden"
    for name in required_fixtures:
        fp = golden_dir / name
        if not fp.is_file():
            violations.append(f"contracts/golden/{name}:1: missing required Golden Contract fixture")
            continue
        try:
            parsed = json.loads(fp.read_text(encoding="utf-8"))
            if not isinstance(parsed, dict) or len(parsed) == 0:
                violations.append(f"contracts/golden/{name}:1: fixture must be a non-empty JSON object")
        except json.JSONDecodeError as exc:
            violations.append(f"contracts/golden/{name}:{exc.lineno}: invalid JSON: {exc.msg}")

    required_tests = [
        "crates/animus-protocol/tests/golden_contracts.rs",
        "desktop/internal/protocol/golden_test.go",
        "web/app/tests/golden-contracts.test.ts",
    ]
    for test_rel in required_tests:
        tp = REPO_ROOT / test_rel
        if not tp.is_file():
            violations.append(f"{test_rel}:1: missing cross-language Golden Contract test suite")
            continue
        content = tp.read_text(encoding="utf-8")
        for fixture in required_fixtures:
            if fixture not in content:
                violations.append(
                    f"{test_rel}:1: Golden Contract test suite does not reference '{fixture}'"
                )

    return violations


# ---------------------------------------------------------------------------
# Gate 7: Version Single Source of Truth (SSOT)
# ---------------------------------------------------------------------------

def gate_7_version_ssot() -> list[str]:
    violations: list[str] = []
    cargo_path = REPO_ROOT / "Cargo.toml"
    cargo_data = parse_toml_text(cargo_path.read_text(encoding="utf-8"))
    ws_ver = cargo_data.get("workspace", {}).get("package", {}).get("version")
    if not isinstance(ws_ver, str) or not re.match(r"^\d+\.\d+\.\d+$", ws_ver):
        violations.append(
            f"Cargo.toml:1: invalid or missing [workspace.package].version ({ws_ver!r})"
        )
        return violations

    def find_line(path: Path, pattern: str) -> tuple[int, re.Match | None]:
        for ln, line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
            m = re.search(pattern, line)
            if m:
                return ln, m
        return 1, None

    # 1. desktop/cmd/animus-desktop/main.go
    go_main = REPO_ROOT / "desktop/cmd/animus-desktop/main.go"
    ln, m = find_line(go_main, r'const\s+defaultVersion\s*=\s*"([^"]+)"')
    if not m:
        violations.append(f"{rel(go_main)}:1: missing `const defaultVersion = \"...\"`")
    elif m.group(1) != ws_ver:
        violations.append(
            f"{rel(go_main)}:{ln}: version mismatch: got '{m.group(1)}', expected '{ws_ver}' (from Cargo.toml)"
        )

    # 2. desktop/mygo.config.ts
    mygo_cfg = REPO_ROOT / "desktop/mygo.config.ts"
    ln, m = find_line(
        mygo_cfg,
        r'isDev\s*\?\s*"([0-9]+\.[0-9]+\.[0-9]+-dev\.[0-9]+)"\s*:\s*"([0-9]+\.[0-9]+\.[0-9]+)"',
    )
    if not m:
        violations.append(
            f"{rel(mygo_cfg)}:1: missing dual-channel default version ternary `isDev ? \"X.Y.Z-dev.N\" : \"X.Y.Z\"`"
        )
    else:
        dev_ver, stable_ver = m.group(1), m.group(2)
        if stable_ver != ws_ver:
            violations.append(
                f"{rel(mygo_cfg)}:{ln}: stable version mismatch: got '{stable_ver}', expected '{ws_ver}'"
            )
        if not dev_ver.startswith(f"{ws_ver}-dev."):
            violations.append(
                f"{rel(mygo_cfg)}:{ln}: dev version mismatch: got '{dev_ver}', expected prefix '{ws_ver}-dev.'"
            )

    # 3 & 4. web/app/package.json & web/docs/package.json
    for pkg_rel in ("web/app/package.json", "web/docs/package.json"):
        pkg_path = REPO_ROOT / pkg_rel
        pkg_data = json.loads(pkg_path.read_text(encoding="utf-8"))
        actual = pkg_data.get("version")
        if actual != ws_ver:
            ln, _ = find_line(pkg_path, r'"version"\s*:')
            violations.append(
                f"{pkg_rel}:{ln}: version mismatch: got '{actual}', expected '{ws_ver}' (from Cargo.toml)"
            )

    # 5. Bonus consistency guard: web/app/src/shared/a2a.ts ANIMUS_VERSION
    a2a_ts = REPO_ROOT / "web/app/src/shared/a2a.ts"
    if a2a_ts.is_file():
        ln, m = find_line(a2a_ts, r'export\s+const\s+ANIMUS_VERSION\s*=\s*"([^"]+)"')
        if not m:
            violations.append(f"{rel(a2a_ts)}:1: missing `export const ANIMUS_VERSION`")
        elif m.group(1) != ws_ver:
            violations.append(
                f"{rel(a2a_ts)}:{ln}: ANIMUS_VERSION mismatch: got '{m.group(1)}', expected '{ws_ver}'"
            )

    # 6. Android Kotlin client: android/app/build.gradle.kts versionName
    android_gradle = REPO_ROOT / "android/app/build.gradle.kts"
    if android_gradle.is_file():
        ln, m = find_line(android_gradle, r'versionName\s*=\s*"([^"]+)"')
        if not m:
            violations.append(f"{rel(android_gradle)}:1: missing `versionName = \"...\"`")
        elif m.group(1) != ws_ver:
            violations.append(
                f"{rel(android_gradle)}:{ln}: versionName mismatch: got '{m.group(1)}', expected '{ws_ver}' (from Cargo.toml)"
            )

    return violations


# ---------------------------------------------------------------------------
# Gate 8: Anti-God-File Production Size Ceiling (<= 750 + Monotonic Ratchet)
# ---------------------------------------------------------------------------

def gate_8_god_file_limit() -> list[str]:
    violations: list[str] = []
    DEFAULT_LIMIT = 750

    # Monotonically-shrinking ratchet allowlist (ADR-004 §2.12).
    # Rules:
    #   - No new files may ever be added here (all new/refactored files MUST be <= 750 prod LOC).
    #   - Existing ratcheted files may NEVER grow beyond their pinned ceiling.
    #   - Once a ratcheted file drops to <= 750 prod LOC, remove it here to lock in the reduction.
    RATCHET_CEILINGS = {
        "crates/animus-protocol/src/a2a.rs": 908,
        "crates/animus-core/src/gene_store.rs": 785,
        "crates/animus-core/src/evolution.rs": 772,
        "web/app/src/shared/a2a.ts": 764,
    }

    scanned: dict[str, int] = {}

    for p in sorted((REPO_ROOT / "crates").rglob("src/**/*.rs")):
        scanned[rel(p)] = len(extract_rust_prod_lines(p.read_text(encoding="utf-8")))

    for p in sorted((REPO_ROOT / "desktop").rglob("*.go")):
        if p.name.endswith("_test.go"):
            continue
        scanned[rel(p)] = len(p.read_text(encoding="utf-8").splitlines())

    for p in sorted((REPO_ROOT / "web/app/src").rglob("*.ts")):
        scanned[rel(p)] = len(p.read_text(encoding="utf-8").splitlines())

    for p in sorted((REPO_ROOT / "web/app/public").rglob("*.js")):
        scanned[rel(p)] = len(p.read_text(encoding="utf-8").splitlines())

    android_src = REPO_ROOT / "android/app/src/main"
    if android_src.is_dir():
        for p in sorted(android_src.rglob("*.kt")):
            scanned[rel(p)] = len(p.read_text(encoding="utf-8").splitlines())

    for f_rel, prod_loc in sorted(scanned.items()):
        limit = RATCHET_CEILINGS.get(f_rel, DEFAULT_LIMIT)
        if prod_loc > limit:
            kind = "ratchet ceiling" if f_rel in RATCHET_CEILINGS else "God-File limit"
            violations.append(
                f"{f_rel}:{prod_loc}: {prod_loc} production lines exceeds {kind} ({limit})"
            )

    for ratcheted_rel, cap in sorted(RATCHET_CEILINGS.items()):
        if ratcheted_rel not in scanned:
            violations.append(
                f"scripts/arch-check.sh: stale ratchet entry '{ratcheted_rel}' no longer exists; remove it"
            )
        elif scanned[ratcheted_rel] <= DEFAULT_LIMIT:
            violations.append(
                f"scripts/arch-check.sh: '{ratcheted_rel}' shrank to {scanned[ratcheted_rel]} <= {DEFAULT_LIMIT} "
                f"(was capped at {cap}); remove its ratchet exemption to lock in the improvement"
            )

    return violations


# ---------------------------------------------------------------------------
# Gate 9: Rust Memory Safety (#![forbid(unsafe_code)] + zero unsafe code)
# ---------------------------------------------------------------------------

def gate_9_rust_forbid_unsafe() -> list[str]:
    violations: list[str] = []
    meta = json.loads(run_cmd(["cargo", "metadata", "--no-deps", "--format-version", "1"]))

    forbid_re = re.compile(r"#\s*!\s*\[\s*forbid\s*\(\s*unsafe_code\s*\)\s*\]")
    allow_unsafe_re = re.compile(r"#\s*!?\s*\[\s*allow\s*\(\s*unsafe_code\s*\)\s*\]")
    unsafe_code_re = re.compile(
        r"\bunsafe\s*(?:\{|(?:extern\s+(?:\"[^\"]*\"\s+)?)?fn\b|trait\b|impl\b)"
    )

    # 9a. Every workspace crate library & binary entrypoint MUST declare #![forbid(unsafe_code)]
    checked_roots: set[str] = set()
    for pkg in meta["packages"]:
        for target in pkg.get("targets", []):
            kinds = set(target.get("kind", []))
            if not (kinds & {"lib", "bin", "cdylib", "dylib", "rlib", "staticlib", "proc-macro"}):
                continue
            src_path = Path(target["src_path"]).resolve()
            if not src_path.is_file():
                violations.append(
                    f"{pkg['name']}:1: missing target entrypoint {src_path}"
                )
                continue
            f_rel = rel(src_path)
            if f_rel in checked_roots:
                continue
            checked_roots.add(f_rel)
            text = src_path.read_text(encoding="utf-8")
            if not forbid_re.search(text):
                violations.append(
                    f"{f_rel}:1: crate/binary entrypoint MUST declare `#![forbid(unsafe_code)]`"
                )

    if len(checked_roots) < 6:
        violations.append(
            f"crates/:1: expected at least 6 crate entrypoints checked for #![forbid(unsafe_code)], found {len(checked_roots)}"
        )

    # 9b. Zero `unsafe {` / `unsafe fn` / `allow(unsafe_code)` across all Rust source files
    for rs_file in sorted((REPO_ROOT / "crates").rglob("src/**/*.rs")):
        f_rel = rel(rs_file)
        text = rs_file.read_text(encoding="utf-8")
        in_block_comment = False
        for ln, raw in enumerate(text.splitlines(), start=1):
            line = raw
            if in_block_comment:
                if "*/" in line:
                    line = line.split("*/", 1)[1]
                    in_block_comment = False
                else:
                    continue
            while "/*" in line:
                before, rest = line.split("/*", 1)
                if "*/" in rest:
                    line = before + " " + rest.split("*/", 1)[1]
                else:
                    line = before
                    in_block_comment = True
                    break

            code_no_strings = strip_rust_comments_and_strings(line)
            if allow_unsafe_re.search(code_no_strings):
                violations.append(
                    f"{f_rel}:{ln}: forbidden allow(unsafe_code) attribute: {raw.strip()}"
                )
            if unsafe_code_re.search(code_no_strings):
                violations.append(
                    f"{f_rel}:{ln}: forbidden unsafe Rust code detected: {raw.strip()}"
                )

    return violations


# ---------------------------------------------------------------------------
# Gate 10: OpenAPI 3.1 & JSON Schema Contract Validation
# ---------------------------------------------------------------------------

def gate_10_contracts_syntax() -> list[str]:
    violations: list[str] = []

    # 10a. Validate all JSON Schema files under contracts/schemas/*.schema.json
    schemas_dir = REPO_ROOT / "contracts/schemas"
    required_schemas = [
        "card-schema.schema.json",
        "profile-config.schema.json",
        "v02-mesh-memory-evolve.schema.json",
    ]
    if not schemas_dir.is_dir():
        violations.append("contracts/schemas:1: directory missing")
    else:
        schema_files = sorted(schemas_dir.glob("*.schema.json"))
        found_names = {p.name for p in schema_files}
        for req in required_schemas:
            if req not in found_names:
                violations.append(f"contracts/schemas/{req}:1: missing required JSON Schema file")
        for sp in schema_files:
            f_rel = rel(sp)
            try:
                doc = json.loads(sp.read_text(encoding="utf-8"))
            except json.JSONDecodeError as exc:
                violations.append(f"{f_rel}:{exc.lineno}: invalid JSON Schema: {exc.msg}")
                continue
            if not isinstance(doc, dict):
                violations.append(f"{f_rel}:1: JSON Schema root must be an object")
                continue
            schema_uri = doc.get("$schema")
            if not isinstance(schema_uri, str) or "json-schema.org" not in schema_uri:
                violations.append(f"{f_rel}:1: missing or invalid '$schema' URI")
            if not isinstance(doc.get("title"), str) or not doc["title"].strip():
                violations.append(f"{f_rel}:1: missing non-empty 'title'")
            if not isinstance(doc.get("type"), str) or not doc["type"].strip():
                violations.append(f"{f_rel}:1: missing root 'type'")
            if "$defs" not in doc and "properties" not in doc:
                violations.append(f"{f_rel}:1: JSON Schema must define '$defs' or 'properties'")

    # 10b. Validate contracts/golden/v02-mesh-memory-evolve.json parses cleanly
    v02_golden = REPO_ROOT / "contracts/golden/v02-mesh-memory-evolve.json"
    if not v02_golden.is_file():
        violations.append("contracts/golden/v02-mesh-memory-evolve.json:1: missing v0.2.0 golden fixture")
    else:
        try:
            gdoc = json.loads(v02_golden.read_text(encoding="utf-8"))
            for key in ("acpProviders", "meshAgentsResponse", "aiMemoryFrame", "selfPrRun", "hotReloadReport"):
                if key not in gdoc:
                    violations.append(
                        f"contracts/golden/v02-mesh-memory-evolve.json:1: missing required key '{key}'"
                    )
        except json.JSONDecodeError as exc:
            violations.append(
                f"contracts/golden/v02-mesh-memory-evolve.json:{exc.lineno}: invalid JSON: {exc.msg}"
            )

    # 10c. Validate contracts/openapi/animus-daemon.openapi.yaml exists & required keys/paths intact
    openapi_path = REPO_ROOT / "contracts/openapi/animus-daemon.openapi.yaml"
    if not openapi_path.is_file():
        violations.append("contracts/openapi/animus-daemon.openapi.yaml:1: missing OpenAPI contract")
        return violations

    openapi_text = openapi_path.read_text(encoding="utf-8")
    required_paths = [
        "/api/v1/health",
        "/api/v1/mesh/hosts",
        "/api/v1/mesh/hosts/{hostId}/agents",
        "/api/v1/mesh/dispatch",
        "/api/v1/mesh/sessions/{hostId}/{sessionId}/{action}",
        "/api/v1/memory/frame",
        "/api/v1/memory/graph",
        "/api/v1/memory/decay",
        "/api/v1/evolve/self-improve",
        "/api/v1/hot-reload",
        "/mcp",
        "/.well-known/agent-card.json",
        "/a2a",
    ]
    required_schemas_oa = [
        "ProblemDetails",
        "HealthResponse",
        "MeshAgentDescriptor",
        "MeshHostSummary",
        "MeshDispatchRequest",
        "MeshDispatchResponse",
        "AiMemoryFrame",
        "CausalMemoryEdge",
        "SelfPrRun",
        "HotReloadReport",
    ]

    try:
        import yaml  # type: ignore
    except ImportError:
        yaml = None

    if yaml is not None:
        try:
            spec = yaml.safe_load(openapi_text)
        except Exception as exc:
            violations.append(
                f"contracts/openapi/animus-daemon.openapi.yaml:1: invalid YAML syntax: {exc}"
            )
            return violations
        if not isinstance(spec, dict):
            violations.append("contracts/openapi/animus-daemon.openapi.yaml:1: root must be a YAML mapping")
            return violations
        oa_ver = str(spec.get("openapi", ""))
        if not oa_ver.startswith("3.1"):
            violations.append(
                f"contracts/openapi/animus-daemon.openapi.yaml:1: expected openapi 3.1.x, got '{oa_ver}'"
            )
        info = spec.get("info")
        if not isinstance(info, dict) or not info.get("title") or not info.get("version"):
            violations.append("contracts/openapi/animus-daemon.openapi.yaml:1: missing info.title or info.version")
        paths_obj = spec.get("paths")
        if not isinstance(paths_obj, dict):
            violations.append("contracts/openapi/animus-daemon.openapi.yaml:1: missing 'paths' mapping")
        else:
            for req_p in required_paths:
                if req_p not in paths_obj:
                    violations.append(
                        f"contracts/openapi/animus-daemon.openapi.yaml:1: missing required OpenAPI path '{req_p}'"
                    )
        schemas_obj = (spec.get("components") or {}).get("schemas") if isinstance(spec.get("components"), dict) else None
        if not isinstance(schemas_obj, dict):
            violations.append("contracts/openapi/animus-daemon.openapi.yaml:1: missing 'components.schemas'")
        else:
            for req_s in required_schemas_oa:
                if req_s not in schemas_obj:
                    violations.append(
                        f"contracts/openapi/animus-daemon.openapi.yaml:1: missing required component schema '{req_s}'"
                    )
    else:
        # Pure-stdlib structural fallback when PyYAML is not installed
        for ln, raw in enumerate(openapi_text.splitlines(), start=1):
            if "\t" in raw:
                violations.append(
                    f"contracts/openapi/animus-daemon.openapi.yaml:{ln}: tab character invalid in YAML"
                )
        if not re.search(r"^openapi:\s*['\"]?3\.1\.", openapi_text, re.M):
            violations.append("contracts/openapi/animus-daemon.openapi.yaml:1: missing `openapi: 3.1.x` header")
        for top_key in ("info:", "components:", "paths:"):
            if not re.search(rf"^{re.escape(top_key)}\s*$", openapi_text, re.M):
                violations.append(
                    f"contracts/openapi/animus-daemon.openapi.yaml:1: missing top-level '{top_key}'"
                )
        for req_p in required_paths:
            if not re.search(rf"^\s{{2}}{re.escape(req_p)}:\s*$", openapi_text, re.M):
                violations.append(
                    f"contracts/openapi/animus-daemon.openapi.yaml:1: missing required OpenAPI path '{req_p}'"
                )
        for req_s in required_schemas_oa:
            if not re.search(rf"^\s{{4}}{re.escape(req_s)}:\s*$", openapi_text, re.M):
                violations.append(
                    f"contracts/openapi/animus-daemon.openapi.yaml:1: missing required component schema '{req_s}'"
                )

    return violations


# ---------------------------------------------------------------------------
# Gate 11: GitHub Actions Supply-Chain 40-Hex Commit SHA Pinning
# ---------------------------------------------------------------------------

def gate_11_workflows_sha_pinning() -> list[str]:
    violations: list[str] = []
    wf_dir = REPO_ROOT / ".github/workflows"
    if not wf_dir.is_dir():
        violations.append(".github/workflows:1: directory missing")
        return violations

    wf_files = sorted(list(wf_dir.glob("*.yml")) + list(wf_dir.glob("*.yaml")))
    if not wf_files:
        violations.append(".github/workflows:1: no workflow YAML files found")
        return violations

    uses_re = re.compile(r"^\s*(?:-\s+)?uses\s*:\s*[\"']?([^\"'\s#]+)[\"']?")
    pinned_action_re = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_./-]+)?@[0-9a-f]{40}$")
    pinned_docker_re = re.compile(r"^docker://.+@sha256:[0-9a-f]{64}$")

    for wf in wf_files:
        f_rel = rel(wf)
        for ln, raw in enumerate(wf.read_text(encoding="utf-8").splitlines(), start=1):
            stripped = raw.strip()
            if not stripped or stripped.startswith("#"):
                continue
            m = uses_re.match(raw)
            if not m:
                continue
            target = m.group(1)
            # Local composite actions (./...) are in-repo and exempt from external SHA pinning
            if target.startswith("./"):
                continue
            if target.startswith("docker://"):
                if not pinned_docker_re.match(target):
                    violations.append(
                        f"{f_rel}:{ln}: unpinned docker action '{target}' (must pin @sha256:<64hex>)"
                    )
                continue
            if not pinned_action_re.match(target):
                violations.append(
                    f"{f_rel}:{ln}: unpinned external GitHub Action '{target}' "
                    f"(must pin a 40-char hex commit SHA, e.g. owner/repo@<40-hex> # vX.Y.Z)"
                )

    return violations


# ---------------------------------------------------------------------------
# Gate 12: Rust L1 Security Ratchet (self-contained scripts/check-rust-l1.sh)
# ---------------------------------------------------------------------------

def gate_12_rust_l1_security() -> list[str]:
    violations: list[str] = []
    script = REPO_ROOT / "scripts/check-rust-l1.sh"
    if not script.is_file():
        return ["scripts/check-rust-l1.sh:1: missing self-contained Rust L1 security ratchet script"]

    proc = subprocess.run(
        ["bash", str(script), "crates"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    combined = "\n".join(part for part in (proc.stdout, proc.stderr) if part)
    if proc.returncode != 0:
        fail_lines = [
            line.strip()
            for line in combined.splitlines()
            if line.lstrip().startswith("[FAIL]")
        ]
        if fail_lines:
            violations.extend(fail_lines)
        else:
            detail = combined.strip().splitlines()[-1] if combined.strip() else f"exit code {proc.returncode}"
            violations.append(f"scripts/check-rust-l1.sh:1: exited {proc.returncode}: {detail}")
    elif "0 error(s)" not in proc.stdout:
        violations.append(
            "scripts/check-rust-l1.sh:1: missing expected '0 error(s)' summary line"
        )

    return violations


# ---------------------------------------------------------------------------
# Main runner
# ---------------------------------------------------------------------------

GATES = [
    ("1/12 Rust Crate DAG & animus-hook <2ms Red Line", gate_1_rust_dag),
    ("2/12 Cargo Workspace Dependency Governance", gate_2_workspace_deps),
    ("3/12 Rust Production Hygiene (.unwrap/.expect/--agent)", gate_3_rust_hygiene),
    ("4/12 Desktop Go Architecture & Purity", gate_4_desktop_go),
    ("5/12 Web & GenUI Security & Design Invariants", gate_5_web_security),
    ("6/12 Cross-Language Golden Contract SSOT", gate_6_golden_contracts),
    ("7/12 Product Version Single Source of Truth", gate_7_version_ssot),
    ("8/12 Anti-God-File Production Line Ceiling", gate_8_god_file_limit),
    ("9/12 Rust Memory Safety (#![forbid(unsafe_code)])", gate_9_rust_forbid_unsafe),
    ("10/12 OpenAPI 3.1 & JSON Schema Contracts", gate_10_contracts_syntax),
    ("11/12 GitHub Actions 40-Hex Commit SHA Pinning", gate_11_workflows_sha_pinning),
    ("12/12 Rust L1 Security Ratchet (scripts/check-rust-l1.sh)", gate_12_rust_l1_security),
]

total_violations = 0
for title, fn in GATES:
    try:
        errs = fn()
    except Exception as exc:
        errs = [f"internal gate error: {exc}"]
    if errs:
        total_violations += len(errs)
        print(f"[arch-check] FAIL [{title}] ({len(errs)} violation(s)):", file=sys.stderr)
        for err in errs:
            print(f"  - {err}", file=sys.stderr)
    else:
        print(f"[arch-check] PASS [{title}]")

if total_violations > 0:
    print(f"[arch-check] FAILED: {total_violations} architectural violation(s) detected.", file=sys.stderr)
    sys.exit(1)

print(f"[arch-check] OK: all {len(GATES)} architecture gates passed.")
PYEOF
