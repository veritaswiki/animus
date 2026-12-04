# Animus Permanent UI/UX Visual & Quality Audit Gate (`UI_VISUAL_GATE`)

> Machine-enforced, fail-closed visual, bilingual i18n, streaming ergonomics, stress-resilience, and bundle-budget acceptance specification for every human or autonomous change touching Animus UI surfaces (`web/`, `desktop/`, `genui`, `generative_ui`).

## 1. Purpose & First Principles

Compiling TypeScript, passing Go unit tests, or running static CSS/HTML linters cannot detect real visual regressions: broken dark/light contrast, horizontal overflow on narrow mobile screens, clipped buttons, overlapping navigation headers, FOUC during locale switches, streaming scroll-hijacking, pill clutter, or silent HTTP error swallowing.

To guarantee flagship craft across both **Web (`web/app`, `web/docs`, `web/shared`)** and **Native GPU Desktop (`desktop/`)**, Animus enforces a **permanent, fail-closed visual & quality gate**:

1. **Developer self-review never counts as acceptance.** Every UI change must be audited by an independent, fresh, read-only reviewer inspecting real rendered PNG screenshots.
2. **Code inference never replaces visual inspection.** Every screenshot in the required viewport × theme × locale × interactive × `break-ui` matrix must be opened and inspected **serially one by one**.
3. **Fail-closed enforcement in autonomous evolution.** Both v1 (`validate_ui_visual_audit`) and flagship v2 (`validate_ui_visual_audit_v2`) gates are compiled directly into [`crates/animus-core/src/self_improve/ui_visual_gate.rs`](../../crates/animus-core/src/self_improve/ui_visual_gate.rs) and wired into `SelfImproveOrchestrator` and `animus-daemon` (`POST /api/v1/evolve/self-improve`).

---

## 2. Flagship Aesthetic, i18n, Streaming & Layout Invariants

Every Web and Native GPU Desktop surface MUST satisfy five permanent engineering and craft invariants before reaching visual sign-off:

### 2.1 90/10 Neutral Color Order & Zero-Pill Iron Law
- **90/10 Neutral Hierarchy**: At least `90%` of visible surface area MUST remain calm, high-contrast neutral canvas, surface, hairline borders (`1px`), and crisp typographic hierarchy (both Dark and Light modes). At most `10%` of pixels may carry purposeful semantic accent (primary CTA, active focus indicator, live streaming state, warning/danger approval actions).
- **Zero-Pill Iron Law**: Decorative pill badges, multi-color tag clouds, and stacked rounded chips are **strictly forbidden** in navigation bars, message headers, session lists, and inspector headers. Replace status pills with clean monospace/tabular typography, `6px` semantic status dots, muted inline metadata separators (`·`), or hairline key-value rows. Reserve rounded action chrome strictly for interactive controls and Guarded Diff approval gates.
- **WCAG AA Contrast**: Primary text, muted metadata, primary CTA buttons, and semantic indicators MUST maintain `>= 4.5:1` contrast in both `dark` and `light` modes.

### 2.2 Dynamic On-Demand Bilingual i18n (`zh-CN` / `en`) & Zero-FOUC
- **Canonical Preference Persistence**: Locale preference (`"system"` | `"zh-CN"` | `"en"`) persists per isolated channel profile via `GET /api/v1/preferences` and `PATCH /api/v1/preferences` (`~/.animus-dev/preferences.json` on `dev`, `~/.animus/preferences.json` on `stable`, atomic `0600`).
- **On-Demand Locale Chunks**: Only the active locale dictionary (`zh-CN` or `en`) is loaded at boot; switching languages dynamically loads the target bundle without full-page reload or state loss.
- **100% Key Parity**: Automated tests MUST assert exact symmetric key parity between `zh-CN` and `en` message catalogs (`0` missing keys, `0` orphan keys, `0` raw untranslated key identifiers leaked into visible DOM/canvas text).
- **Zero-FOUC & CJK/Latin Stability**: Initial paint MUST resolve the effective locale before exposing visible UI chrome (`0` Flash of Untranslated Content) and maintain zero clipping or horizontal overflow across both compact CJK labels and longer English phrases at `390×844`.

### 2.3 Frontend Bundle-Size Budget Assertions (`bundle_budget_passed`)
- Every Web UI build MUST run deterministic size-budget checks verifying:
  - Initial boot JS + CSS payload remains strictly within the repository budget ceiling (zero heavy runtime frameworks, zero unshaken icon/font packs, zero inline duplicate locale bundles).
  - Non-active locale dictionaries stay lazily split outside the initial critical-path chunk.
  - Passing the size assertion is recorded explicitly as `bundleBudgetPassed: true` in `UiVisualAuditEvidence` and enforced fail-closed by `validate_ui_visual_audit_v2`.

### 2.4 Paced Semantic Streaming, Smart Sticky Scroll & 3-Layer Thinking/Tool Disclosure
- **Paced Semantic Streaming**: Clients consume canonical `DaemonStreamEvent` frames (`thinking_delta`, `thinking_summary`, `tool_activity_group`, `text_delta`, `gen_ui_card`, `gen_ui_widget`) via frame-paced rendering (`requestAnimationFrame` / bounded coalescing) to deliver smooth, jitter-free token cadence without layout thrash.
- **Smart Sticky Scroll**:
  - While anchored near the bottom of the transcript, incoming streaming chunks follow smoothly.
  - The instant the user scrolls upward (wheel, trackpad, touch, or scrollbar drag), auto-scroll yields immediately and NEVER fights the user; a subtle, non-obtrusive "Jump to latest" affordance appears until the user returns to the bottom.
- **3-Layer Progressive Disclosure (Thinking & Tool Timelines)**:
  1. **Layer 1 — Ambient One-Line Summary**: Active reasoning streams live with elapsed timer and optional `phase_label`; upon receiving `thinking_summary`, the block transitions cleanly according to `UiPreferences.thinkingDisplay`:
     - `auto_collapse` (default): collapses smoothly into a single muted summary line (`ThinkingSummary.summary` + `duration_ms`).
     - `always_hide`: hides reasoning chrome completely while keeping transcript flow uninterrupted.
     - `always_expand`: keeps full reasoning trace expanded for deep debugging.
  2. **Layer 2 — Grouped Semantic Tool Timeline (`ToolActivityGroup`)**: Consecutive tool invocations collapse into a single semantic group row (`semantic_label`, `completed_count / total_count`, `duration_ms`, and category iconography for `read` / `edit` / `exec` / `test` / `search` / `mesh`) instead of flooding the transcript with raw JSON tool cards.
  3. **Layer 3 — On-Demand Detail Drawer**: Clicking an individual `ToolActivityStep` reveals its `target`, `exit_code`, `diff_summary`, and full payload/diff inside the inspector or expandable step drawer without bloating the main conversation column.

### 2.5 De-Cluttered Left Sidebar & AmpCode-Grade 4-Panel Right Inspector
- **De-Cluttered Left Sidebar**: Dedicated strictly to workspace navigation (sessions, hosts/loci switcher, channel identity, and compact preferences trigger). Zero redundant telemetry widgets, zero multi-row KPI cards, and zero pill clutter in the left rail.
- **Collapsible AmpCode-Grade 4-Panel Right Inspector**: Toggled cleanly via `UiPreferences.inspectorVisible` (default `true` on desktop `>= 1280px`, drawer overlay on `1024×768` / `390×844`) and organized into 4 focused, crisp panels:
  1. **Context & Budget** (live `ContextMeter`, KV-cache hit rate, rollover action, AI Memory Frame byte meter)
  2. **Tools & Diffs** (selected `ToolActivityGroup` / `ToolActivityStep` timeline, unified diff preview, exit codes)
  3. **Mesh & NOEMA Field** (connected hosts, ACP agents, NOEMA polycentric loci & Living Mitosis status)
  4. **Approvals & Verification** (Guarded Diff HITL challenges, Self-PR 4-layer verification gate evidence)

---

## 3. Four-Step Mandatory Visual Gate Protocol

### Step 1: Multi-Viewport × Dual-Theme × Bilingual × Interactive × `break-ui` Real Capture

Every UI audit MUST render the live interface in a real browser or native GPU window and capture real PNG screenshots across the full upgraded matrix:

| Dimension | Mandatory Coverage | Notes |
|---|---|---|
| **Viewports** | `1440×900` (desktop), `1024×768` (narrow desktop), `390×844` (mobile) | Normalized as `1440x900`, `1024x768`, `390x844` |
| **Themes** | `dark`, `light` | Verified via real `UiPreferences.theme` switcher and `prefers-color-scheme` emulation |
| **Locales (v2 Mandatory)** | `zh-CN`, `en` | Verified via real `UiPreferences.language` switcher (`PATCH /api/v1/preferences`), asserting `0` FOUC and `0` untranslated keys |
| **Interactive Flows** | Empty state, populated streaming transcript (`thinking_delta` -> `thinking_summary` auto-collapse + `tool_activity_group` Layer 1/2/3 expand), Smart Sticky Scroll yield & jump-to-latest, `thinkingDisplay` (`auto_collapse`/`always_hide`/`always_expand`) toggle, Right Inspector 4-panel switching + `inspectorVisible` collapse, host & ACP agent switching, `Prompt`/`Steer` dispatch, GenUI cards, Self-PR 4-layer gate cards, modal & clipboard-denial fallback, keyboard `Tab` focus visibility, error banner state (`HTTP 502` / RFC 9457), and Demo enter/exit reset | Reviewer must perform real clicks, scrolling, typing, and preference persistence reloads—not static landing captures only |
| **`break-ui` Extreme Stress Data (v2 Mandatory)** | Inject adversarial dirty fixtures: 200-char unbroken URLs/SHA-256 tokens, deeply nested file paths, 50+ rapid `ToolActivityStep` rows, mixed CJK + emoji + long German/English headings, empty/null optional fields, and burst streaming updates | Assert `scrollWidth <= clientWidth` (`0px` horizontal overflow), clean truncation/wrapping, zero clipped buttons, zero layout collapse, and record `breakUiChecked: true` |
| **Hard DOM / Console / Bundle Metrics** | `scrollWidth <= clientWidth` (`0px` horizontal overflow), `0` console errors, `0` uncaught page exceptions, `0` topbar/header element overlaps, Light/Dark WCAG AA contrast `>= 4.5:1`, `bundleBudgetPassed == true` | Recorded into an out-of-repo `metrics.json` alongside PNGs |

**Serial Screenshot Inspection Rule**:
- Every generated PNG MUST be read and audited **serially one image at a time** (never issue parallel multi-image reads that risk cancellation or skipped inspection).
- All temporary capture scripts, PNG artifacts, and metric JSON files MUST live strictly **outside the repository** (e.g. a scratch/temp directory) and all browser/mock-server child processes MUST be terminated after capture.

### Step 2: Independent Clean Reviewer & Top-Tier Model Policy

| Role / Policy | Requirement |
|---|---|
| **Isolation** | Run in a **clean, independent, read-only reviewer session** with zero shared authoring context and strict read-only access to the repository under review. |
| **Persona** | Act as a demanding real human user + Apple/Swiss product designer: audit 90/10 neutral restraint, Zero-Pill cleanliness, bilingual CJK/Latin typography rhythm, streaming scroll ergonomics, 3-layer disclosure clarity, right-inspector density, and `break-ui` resilience. |
| **Mandatory Top-Tier Reviewer Models** | Every UI/UX visual & aesthetic audit MUST use a top-tier frontier model at its compliant maximum reasoning effort: **`Gemini 4 Neon (xhigh)`** (`gemini-4-neon-xhigh` or `reviewerModel: "gemini-4-neon"` + `reviewerReasoningLevel: "xhigh"`) **OR** **`Gemini 4 Carbon (high)`** (`gemini-4-carbon-high` or `reviewerModel: "gemini-4-carbon"` + `reviewerReasoningLevel: "high"`). Provider prefixes (`antigravity/`, `agy-tui/`, `magpie/`, etc.) are normalized automatically; lower tiers (`low`, `medium`, or non-`xhigh` for Neon / non-`high` for Carbon) are rejected fail-closed. |
| **Optional Dual-Model Cross-Sign-Off (Primary Cloud / Linux Host)** | On the primary Linux/cloud orchestrator host, major milestone releases or flagship UI overhauls may optionally layer **`Claude Opus 5.5 (medium)`** (`claude-opus-5-5-medium` or `reviewerModel: "claude-opus-5-5"` + `reviewerReasoningLevel: "medium"`) for dual-model aesthetic cross-sign-off. **Global Guardrail**: `claude-opus-5-5` is **strictly capped at `medium` — `high` / `xhigh` is permanently forbidden and rejected fail-closed**. |
| **Forbidden Low-Tier / Fast / Retired Models (Visual & Aesthetic Ban List)** | **`Gemini 4 Hydrogen (HY)`** (`gemini-4-hydrogen`, `hydrogen`, `hy4`), **`DeepSeek V4.1 Flash`** (`deepseek-v4.1-flash`, `deepseek_v4.1_flash`, `deepseek-v4-flash`), and **all** fast/low-tier model families (`flash`, `lite`, `mini`, `haiku`) as well as any non-whitelisted model are **permanently prohibited for UI/UX visual & aesthetic review** and automatically rejected fail-closed by code validation. Fast/low-tier models miss subtle typographic rhythm, visual hierarchy, contrast, and craft regressions. |

### Step 3: Severity Classification, Targeted Iteration & `<= 3` Round Circuit Breaker

Every defect reported by the independent reviewer MUST be classified by severity and bound to **`screenshot path + viewport/theme/locale + reproduction steps + concrete fix`**:

- **P0 (Blocking)**: Unusable workflow, broken layout, horizontal overflow (`break-ui` or normal), element overlap obscuring controls, uncaught JS/runtime exception, broken locale FOUC / raw i18n keys, scroll-fighting during streaming, bundle-budget breach, silent API failure, or broken security/isolation state.
- **P1 (Major Visual / UX Defect)**: Noticeably poor aesthetics, pill-clutter violation of Zero-Pill / 90-10 order, cramped sidebar/inspector, failed WCAG AA contrast (`< 4.5:1`), stale state leakage across transitions, or awkward disclosure feedback.
- **P2 (Polish)**: Minor non-blocking refinement notes (logged transparently without blocking merge).

**Exit Criteria & Circuit Breaker**:
- Acceptance requires **`P0: 0, P1: 0`**, `interactive_checks_passed == true`, and for flagship v2 audits: `locales` covering `["zh-CN", "en"]`, `break_ui_checked == true`, and `bundle_budget_passed == true`.
- When P0/P1 findings occur, apply targeted fixes and launch a **fresh** independent reviewer session for the next round (`Round 2`, `Round 3`).
- **Hard `<= 3` Round Circuit Breaker (`MAX_UI_VISUAL_AUDIT_ROUNDS = 3`)**: `iteration_round` MUST be within `1..=3`. If P0/P1 issues still persist after Round 3, autonomous iteration MUST halt immediately and escalate to a human operator.

### Step 4: Platform Execution Environments & Channel / TCC Isolation

| Target Surface | Execution Environment | Mandatory Isolation & Honesty Rules |
|---|---|---|
| **Web (`web/app`, `web/docs`, `web/shared`)** | Local Headless Chrome / Chromium CDP or Playwright (or cross-host macOS browser) against a local static + mock API server | Never commit `node_modules/`, `dist/`, or PNG captures; clean up Chrome & Node child processes after each audit round. Visual sign-off MUST use **`Gemini 4 Neon (xhigh)`** or **`Gemini 4 Carbon (high)`** (optionally layered with **`Claude Opus 5.5 (medium)`** on the primary Linux/cloud host; `Gemini 4 Hydrogen` and all fast/low-tier models are strictly forbidden). |
| **MyGo GPU Desktop (`desktop/`)** | Cross-host Apple Silicon macOS (e.g. MacBook Air) | **Strictly isolated to `dev` channel** (`ANIMUS_CHANNEL=dev`, `~/.animus-dev/`, `Animus Dev.app`, `wiki.veritas.animus.dev`, `127.0.0.1:17421`). **NEVER touch `stable`** (`Animus.app`, `~/.animus/`, `127.0.0.1:17420`). Native Metal visual audits on the MacBook Air `dev` channel MUST equally use **`Gemini 4 Neon (xhigh)`** or **`Gemini 4 Carbon (high)`** (never `Gemini 4 Hydrogen (HY)` or any fast/low-tier model). Use MyGo `CapturePage()` / native window capture; if macOS TCC (Screen Recording or Accessibility) blocks headless GUI capture, **report the exact TCC block honestly**—never fabricate visual PASS evidence. |

---

## 4. Built-In Fail-Closed Code Enforcement

The visual gate is permanently embedded in the Rust core self-improvement pipeline at [`crates/animus-core/src/self_improve/ui_visual_gate.rs`](../../crates/animus-core/src/self_improve/ui_visual_gate.rs) and invoked automatically by [`SelfImproveOrchestrator`](../../crates/animus-core/src/self_improve.rs) (both CLI `animus evolve self-improve` and daemon `POST /api/v1/evolve/self-improve`):

1. **Surface Detection (`touches_ui_surface` + `extract_diff_changed_paths`)**: Inspects both executor-reported `changed_files` and unified git diff headers (`diff --git` / `+++ b/`). Any path touching `web/`, `desktop/`, `genui`, or `generative_ui` activates the mandatory visual gate.
2. **Fail-Closed v1 Backwards-Compatible Validation (`validate_ui_visual_audit`)**: Rejects the run into `SelfPrStage::Rejected` (preventing PR creation and Guarded HITL approval challenge creation) if:
   - `UiVisualAuditEvidence` is missing (`None`);
   - `reviewer_model` is empty;
   - `reviewer_model` matches any forbidden low-tier / fast / retired model pattern (case-insensitive): `gemini-4-hydrogen`, `hydrogen`, `hy4`, `deepseek-v4.1-flash`, `deepseek_v4.1_flash`, `deepseek-v4-flash`, `flash`, `lite`, `mini`, or `haiku`;
   - Normalized `reviewer_model` (after stripping provider prefixes such as `antigravity/`, `agy-tui/`, `magpie/`) is outside the explicit top-tier aesthetic whitelist (`APPROVED_TOP_TIER_REVIEWER_MODELS`: `gemini-4-neon`, `gemini-4-carbon`, `claude-opus-5-5`);
   - Reasoning tier (supplied via `reviewer_reasoning_level` / `reviewerReasoningLevel` or canonical `-xhigh` / `-high` / `-medium` suffix on `reviewer_model`) is missing, conflicting, or does not match the sole compliant maximum tier for the model:
     - `gemini-4-neon` MUST run at `xhigh` (`low` / `medium` / `high` rejected fail-closed);
     - `gemini-4-carbon` MUST run at `high` (`low` / `medium` / `xhigh` rejected fail-closed);
     - `claude-opus-5-5` MUST run strictly at `medium` (**`high` / `xhigh` is permanently forbidden per global routing guardrail and rejected fail-closed**);
   - `iteration_round` is `0` or `> 3` (`MAX_UI_VISUAL_AUDIT_ROUNDS`);
   - Any required viewport (`1440x900`, `1024x768`, `390x844`) or theme (`dark`, `light`) is absent;
   - `locales` is non-empty yet omits either `"zh-CN"` or `"en"`;
   - `screenshot_paths` contains zero non-empty paths;
   - `interactive_checks_passed` is `false`;
   - `p0_count > 0` or `p1_count > 0`.
3. **Fail-Closed Flagship v2 Validation (`validate_ui_visual_audit_v2`)**: Enforces every v1 invariant (including the top-tier model whitelist, low-tier/Hydrogen ban list, and compliant reasoning tier) plus:
   - `locales` MUST cover both `"zh-CN"` and `"en"` (`REQUIRED_UI_LOCALES`);
   - `break_ui_checked` MUST be `true`;
   - `bundle_budget_passed` MUST be `true`.
4. **Self-PR Evidence Card Embedding (`format_ui_visual_audit_section`)**: When the visual gate passes, `format_pr_evidence_card_with_visual_audit` automatically appends both **Reviewer Model** and **Reviewer Reasoning Level** (`xhigh` / `high` / `medium`), viewport × theme matrix, verified bilingual locales, `Break-UI Stress Check` & `Bundle Budget` statuses, verified screenshot count, iteration round (`round/3`), and `P0 / P1 / P2` findings summary directly into the PR evidence body alongside the 4-layer verification gates (`PrivacyScan`, `ArchCheck`, `UnitAndContractTests`, `ShadowReplay`).
