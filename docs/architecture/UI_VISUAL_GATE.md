# Animus Permanent UI/UX Visual Audit Gate (`UI_VISUAL_GATE`)

> Machine-enforced, fail-closed visual and interactive acceptance specification for every human or autonomous change touching Animus UI surfaces (`web/`, `desktop/`, `genui`, `generative_ui`).

## 1. Purpose & First Principles

Compiling TypeScript, passing Go unit tests, or running static CSS/HTML linters cannot detect real visual regressions: broken dark/light contrast, horizontal overflow on narrow mobile screens, clipped buttons, overlapping navigation headers, stale state after exiting demo mode, or silent HTTP error swallowing.

To guarantee production-grade craft across both **Web (`web/app`, `web/docs`, `web/shared`)** and **Native GPU Desktop (`desktop/`)**, Animus enforces a **permanent four-step visual & interactive gate**:

1. **Developer self-review never counts as acceptance.** Every UI change must be audited by an independent, fresh, read-only reviewer inspecting real rendered PNG screenshots.
2. **Code inference never replaces visual inspection.** Every screenshot in the required viewport × theme × interactive matrix must be opened and inspected **serially one by one**.
3. **Fail-closed enforcement in autonomous evolution.** The gate is compiled directly into `crates/animus-core/src/self_improve/ui_visual_gate.rs` and wired into `SelfImproveOrchestrator` and `animus-daemon` (`POST /api/v1/evolve/self-improve`).

---

## 2. Four-Step Mandatory Visual Gate Protocol

### Step 1: Multi-Viewport × Dual-Theme × Interactive Real Capture

Every UI audit MUST render the live interface in a real browser or native GPU window and capture real PNG screenshots across the full mandatory matrix:

| Dimension | Mandatory Coverage | Notes |
|---|---|---|
| **Viewports** | `1440×900` (desktop), `1024×768` (narrow desktop), `390×844` (mobile) | Normalized as `1440x900`, `1024x768`, `390x844` |
| **Themes** | `dark`, `light` | Verified via real UI theme switcher and `prefers-color-scheme` emulation |
| **Interactive Flows** | Empty state, populated state, host & ACP agent switching, `Prompt`/`Steer` dispatch, GenUI cards, Self-PR 4-layer gate cards, modal interactions (including Clipboard permission denial fallback), keyboard `Tab` focus visibility, error banner state (e.g. HTTP `502`), and Demo enter/exit reset | Reviewer must perform real clicks, typing, and state transitions—not static landing captures only |
| **Hard DOM / Console Metrics** | `scrollWidth <= clientWidth` (`0px` horizontal overflow), `0` console errors, `0` uncaught page exceptions, `0` topbar/header element overlaps, Light/Dark primary CTA & status pill WCAG AA contrast `>= 4.5:1` | Recorded into an out-of-repo `metrics.json` alongside PNGs |

**Serial Screenshot Inspection Rule**:
- Every generated PNG MUST be read and audited **serially one image at a time** (never issue parallel multi-image reads that risk cancellation or skipped inspection).
- All temporary capture scripts, PNG artifacts, and metric JSON files MUST live strictly **outside the repository** (e.g. a scratch/temp directory) and all browser/mock-server child processes MUST be terminated after capture.

### Step 2: Independent Clean Short-Session Reviewer & Model Policy

| Role / Policy | Requirement |
|---|---|
| **Isolation** | Run in a **clean, independent, read-only short session** with zero shared authoring context and strict read-only access to the repository under review. |
| **Persona** | Act as a demanding real human user + Apple/Swiss product designer: check typography hierarchy, spacing rhythm, alignment, contrast after theme switches, clipping, redundant engineering jargon, and interaction ergonomics. |
| **Default Reviewer Model** | **`Gemini 4 Hydrogen (medium)`** (`gemini-4-hydrogen`) — optimized for crisp, short-session visual and interactive critique without long-session drift. |
| **Major Release Escalation** | For major milestone releases or foundational design overhauls, low-frequency escalation to **`Claude Opus 5.5 (medium)`** (`claude-opus-5-5`, strictly `medium`, never `high`) is permitted. |
| **Retired / Forbidden Models** | Retired low-cost models such as **`DeepSeek V4.1 Flash`** (`deepseek-v4.1-flash`, `deepseek_v4.1_flash`, `deepseek-v4-flash`) are **permanently banned** and automatically rejected by code validation. |

### Step 3: Severity Classification, Targeted Iteration & `<= 3` Round Circuit Breaker

Every defect reported by the independent reviewer MUST be classified by severity and bound to **`screenshot path + viewport/theme + reproduction steps + concrete fix`**:

- **P0 (Blocking)**: Unusable workflow, broken layout, horizontal overflow, element overlap obscuring controls, uncaught JS/runtime exception, silent API failure, or broken security/isolation state.
- **P1 (Major Visual / UX Defect)**: Noticeably poor aesthetics, cramped layout, failed WCAG AA contrast (`< 4.5:1`), stale state leakage across transitions, or awkward interaction feedback.
- **P2 (Polish)**: Minor non-blocking refinement notes (logged transparently without blocking merge).

**Exit Criteria & Circuit Breaker**:
- Acceptance requires **`P0: 0, P1: 0`** and `interactive_checks_passed == true`.
- When P0/P1 findings occur, apply targeted fixes and launch a **fresh** independent reviewer session for the next round (`Round 2`, `Round 3`).
- **Hard `<= 3` Round Circuit Breaker (`MAX_UI_VISUAL_AUDIT_ROUNDS = 3`)**: `iteration_round` MUST be within `1..=3`. If P0/P1 issues still persist after Round 3, autonomous iteration MUST halt immediately and escalate to a human operator.

### Step 4: Platform Execution Environments & Channel / TCC Isolation

| Target Surface | Execution Environment | Mandatory Isolation & Honesty Rules |
|---|---|---|
| **Web (`web/app`, `web/docs`, `web/shared`)** | Local Headless Chrome / Chromium CDP or Playwright (or cross-host macOS browser) against a local static + mock API server | Never commit `node_modules/`, `dist/`, or PNG captures; clean up Chrome & Node child processes after each audit round. |
| **MyGo GPU Desktop (`desktop/`)** | Cross-host Apple Silicon macOS (e.g. MacBook Air) | **Strictly isolated to `dev` channel** (`ANIMUS_CHANNEL=dev`, `~/.animus-dev/`, `Animus Dev.app`, `wiki.veritas.animus.dev`, `127.0.0.1:17421`). **NEVER touch `stable`** (`Animus.app`, `~/.animus/`, `127.0.0.1:17420`). Use MyGo `CapturePage()` / native window capture; if macOS TCC (Screen Recording or Accessibility) blocks headless GUI capture, **report the exact TCC block honestly**—never fabricate visual PASS evidence. |

---

## 3. Built-In Fail-Closed Code Enforcement

The visual gate is permanently embedded in the Rust core self-improvement pipeline at [`crates/animus-core/src/self_improve/ui_visual_gate.rs`](../../crates/animus-core/src/self_improve/ui_visual_gate.rs) and invoked automatically by [`SelfImproveOrchestrator`](../../crates/animus-core/src/self_improve.rs) (both CLI `animus evolve self-improve` and daemon `POST /api/v1/evolve/self-improve`):

1. **Surface Detection (`touches_ui_surface` + `extract_diff_changed_paths`)**: Inspects both executor-reported `changed_files` and unified git diff headers (`diff --git` / `+++ b/`). Any path touching `web/`, `desktop/`, `genui`, or `generative_ui` activates the mandatory visual gate.
2. **Fail-Closed Validation (`validate_ui_visual_audit`)**: Rejects the run into `SelfPrStage::Rejected` (preventing PR creation and Guarded HITL approval challenge creation) if:
   - `UiVisualAuditEvidence` is missing (`None`);
   - `reviewer_model` is empty or matches any retired pattern (`deepseek-v4.1-flash`, `deepseek_v4.1_flash`, `deepseek-v4-flash`);
   - `iteration_round` is `0` or `> 3` (`MAX_UI_VISUAL_AUDIT_ROUNDS`);
   - Any required viewport (`1440x900`, `1024x768`, `390x844`) or theme (`dark`, `light`) is absent;
   - `screenshot_paths` contains zero non-empty paths;
   - `interactive_checks_passed` is `false`;
   - `p0_count > 0` or `p1_count > 0`.
3. **Self-PR Evidence Card Embedding (`format_ui_visual_audit_section`)**: When the visual gate passes, `format_pr_evidence_card_with_visual_audit` automatically appends the reviewer model, viewport × theme matrix, verified screenshot count, iteration round (`round/3`), and `P0 / P1 / P2` findings summary directly into the PR evidence body alongside the 4-layer verification gates (`PrivacyScan`, `ArchCheck`, `UnitAndContractTests`, `ShadowReplay`).
