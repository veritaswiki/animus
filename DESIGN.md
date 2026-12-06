---
name: Animus Design System (VeritasWiki v2.0)
description: Three-theme visual and micro-interaction contract fusing Heptabase (Crisp White Desk, 7-color spatial cards, zoom-invariant sections) and Amp (Chalk White ink buttons, Carbon Noir workbench, Kuro Forest tints, tactile OKLCH micro-interactions) for lectio.wiki, cardo.wiki, clavis.wiki, animus, and norma.
colors:
  primary: "#166534"
  white-shell: "#FAFAF8"
  white-canvas: "#F7F7F7"
  white-board: "#EEEDED"
  white-sheet: "#FFFFFF"
  white-input: "#FCFCFC"
  white-muted-bg: "#EBEBEB"
  white-border: "#E6E6E4"
  white-border-strong: "#D4D4D0"
  white-ink-primary: "#141414"
  white-ink-reading: "#2E2E2E"
  white-ink-secondary: "#595959"
  white-ink-muted: "#666560"
  paper-canvas: "#F7F5F0"
  paper-surface: "#EFECE4"
  paper-sheet: "#FCFBF8"
  paper-border: "#DFDBD1"
  paper-border-strong: "#C5BFB3"
  paper-ink-primary: "#1F1E1C"
  paper-ink-secondary: "#524F49"
  paper-ink-muted: "#66625B"
  carbon-canvas: "#0B0D0C"
  carbon-board: "#141615"
  carbon-surface: "#121614"
  carbon-sheet: "#191F1C"
  kuro-forest: "#182A1F"
  carbon-border: "#262D29"
  carbon-border-strong: "#39433D"
  parchment-ink: "#ECEAE0"
  parchment-secondary: "#B4B6AA"
  parchment-muted: "#8E9288"
  amp-ink-hover: "#292929"
  amp-ember-light: "#B84312"
  amp-ember-dark: "#F6833B"
  research-blue-light: "#1967D2"
  research-blue-dark: "#5EA0FF"
  pine-teal-light: "#0E6F68"
  pine-teal-dark: "#2DD4BF"
  kuro-pine-light: "#166534"
  kuro-pine-dark: "#34D399"
  status-warn-light: "#8F5810"
  status-warn-dark: "#FBBF24"
  status-danger-light: "#B42318"
  status-danger-dark: "#F87171"
  wb-yellow-light: "#F5EBC8"
  wb-red-light: "#F5D6D8"
  wb-blue-light: "#D1E4EE"
  wb-green-light: "#D7E4D0"
  wb-orange-light: "#F5E0CA"
  wb-purple-light: "#DFD8EC"
  wb-grey-light: "#E3E3E3"
  wb-yellow-dark: "#3F3427"
  wb-red-dark: "#3B2826"
  wb-blue-dark: "#202E38"
  wb-green-dark: "#26312A"
  wb-orange-dark: "#3D2E22"
  wb-purple-dark: "#31283B"
  wb-connection-neutral: "#ADADAD"
  teal-ink-dark: "#04211E"
typography:
  display:
    fontFamily: "Instrument Sans, IBM Plex Sans, -apple-system, BlinkMacSystemFont, PingFang SC, Noto Sans SC, sans-serif"
    fontSize: "2.25rem"
    fontWeight: 500
    lineHeight: 1.12
    letterSpacing: "-0.03em"
  headline:
    fontFamily: "IBM Plex Sans, Inter, -apple-system, BlinkMacSystemFont, PingFang SC, Noto Sans SC, sans-serif"
    fontSize: "1.375rem"
    fontWeight: 600
    lineHeight: 1.28
    letterSpacing: "-0.02em"
  title:
    fontFamily: "IBM Plex Sans, Inter, -apple-system, BlinkMacSystemFont, PingFang SC, Noto Sans SC, sans-serif"
    fontSize: "1.0625rem"
    fontWeight: 600
    lineHeight: 1.38
    letterSpacing: "-0.015em"
  body:
    fontFamily: "Inter, IBM Plex Sans, -apple-system, BlinkMacSystemFont, PingFang SC, Noto Sans SC, sans-serif"
    fontSize: "0.9375rem"
    fontWeight: 400
    lineHeight: 1.6
    letterSpacing: "0em"
  reading:
    fontFamily: "Source Serif 4, Iowan Old Style, Noto Serif SC, Songti SC, Georgia, serif"
    fontSize: "1.125rem"
    fontWeight: 400
    lineHeight: 1.72
    letterSpacing: "0em"
  label:
    fontFamily: "Inter, IBM Plex Sans, -apple-system, BlinkMacSystemFont, PingFang SC, Noto Sans SC, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 500
    lineHeight: 1.4
    letterSpacing: "0em"
  mono:
    fontFamily: "Berkeley Mono, JetBrains Mono, SF Mono, ui-monospace, Menlo, Consolas, monospace"
    fontSize: "0.8125rem"
    fontWeight: 400
    lineHeight: 1.5
    letterSpacing: "0em"
rounded:
  xs: "4px"
  sm: "6px"
  md: "8px"
  lg: "12px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "16px"
  lg: "24px"
  xl: "32px"
  xxl: "48px"
components:
  button-ink-white:
    backgroundColor: "{colors.white-ink-primary}"
    textColor: "{colors.white-sheet}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 16px"
    height: "36px"
  button-ink-white-hover:
    backgroundColor: "{colors.amp-ink-hover}"
    textColor: "{colors.white-sheet}"
  button-accent-white:
    backgroundColor: "{colors.research-blue-light}"
    textColor: "{colors.white-sheet}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 16px"
    height: "36px"
  button-accent-dark:
    backgroundColor: "{colors.amp-ember-dark}"
    textColor: "{colors.carbon-canvas}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 16px"
    height: "36px"
  button-secondary-white:
    backgroundColor: "{colors.white-sheet}"
    textColor: "{colors.white-ink-reading}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 14px"
    height: "36px"
  button-secondary-dark:
    backgroundColor: "{colors.carbon-sheet}"
    textColor: "{colors.parchment-ink}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 14px"
    height: "36px"
  card-white:
    backgroundColor: "{colors.white-sheet}"
    textColor: "{colors.white-ink-reading}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "16px"
  card-paper:
    backgroundColor: "{colors.paper-sheet}"
    textColor: "{colors.paper-ink-primary}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "16px"
  card-dark:
    backgroundColor: "{colors.carbon-sheet}"
    textColor: "{colors.parchment-ink}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "16px"
  input-white:
    backgroundColor: "{colors.white-input}"
    textColor: "{colors.white-ink-primary}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "8px 12px"
    height: "38px"
  input-dark:
    backgroundColor: "{colors.carbon-surface}"
    textColor: "{colors.parchment-ink}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "8px 12px"
    height: "38px"
  topbar-white:
    backgroundColor: "{colors.white-canvas}"
    textColor: "{colors.white-ink-reading}"
    typography: "{typography.label}"
    padding: "0 16px"
    height: "44px"
  topbar-dark:
    backgroundColor: "{colors.carbon-surface}"
    textColor: "{colors.parchment-ink}"
    typography: "{typography.label}"
    padding: "0 16px"
    height: "44px"
---

# Design System: VeritasWiki Design System

## Overview

### Repository Activation (`animus`)

- **Active Single-Voice Accent**: **Kuro Pine / Phosphor Emerald** (`{colors.kuro-pine-light}` Light 7.13:1 · `{colors.kuro-pine-dark}` Dark 10.14:1) — exclusively activated for `animus` cockpit focus halos, active session links, live telemetry dots, and guarded approval confirmations.
- **Three-Theme Alignment**: Crisp White Studio (`{colors.white-canvas}` / `{colors.white-sheet}`), Warm Paper Editorial (`{colors.paper-canvas}` / `{colors.paper-sheet}`), and Carbon Noir Workbench (`{colors.carbon-canvas}` / `{colors.carbon-surface}`).
- **Verification**: Enforced via `node $CANON_ROOT/l1-gates/check-design-md.mjs DESIGN.md` and `web/app` WCAG AA token contrast + strict CSP tests.


**Creative North Star: "Pure Drafting Paper × Precision Ink Workbench"**

Extracted directly from the production CSS and live spatial craft of **Heptabase** and **Amp (`ampcode.com`)**, this design system unifies all `*.wiki` projects (`lectio.wiki`, `cardo.wiki`, `clavis.wiki`, `animus`, and `norma`) around **three first-class themes**—anchored by a crisp, gallery-bright **White Studio** default that both Heptabase and Amp excel at, paired with a **Warm Paper** reading mode and **Carbon Noir** dark workbench.

In **Crisp White Studio** (Default Light), pure white cards (`#FFFFFF`) rest cleanly on a whispered gallery-grey chrome (`#F7F7F7`) and architectural drafting whiteboard (`#EEEDED`), paired with Amp's chalk shell (`#FAFAF8`) and restrained graphite-ink primary actions (`#141414`). In **Warm Paper Editorial**, long-form reading surfaces soften into warm linen eggshell (`#F7F5F0` / `#FCFBF8`) for multi-hour eye comfort. In **Carbon Noir Workbench**, surfaces step cleanly through Amp's organic carbon obsidian (`#0B0D0C`), Kuro Forest structural washes (`#182A1F`), and warm parchment ink (`#ECEAE0`).

Beyond colors, this contract captures every tactile detail that separates Heptabase and Amp from generic apps: Heptabase's zoom-invariant section titles (`--label-scale: calc(1 / var(--board-zoom))`), bottom card fade dissolve (`--preview-blur`), `0.5px` Retina top specular highlight, dual focus halo (`inset 1px + 2px aura`), detached top-right Quick-Look `× Close N` action capsule, 7-color pastel card/section/arrow grammar, and single-letter whiteboard hotkeys; fused with Amp's dark-ink white-theme buttons, `Hold-to-Confirm` charge confirmation, OKLCH `Pending Shimmer`, `Save-Status Pulse`, physics `Typing Dots`, and horizontal `Chip Fade Mask`.

**Key Characteristics:**
- **Three First-Class Themes:** `Crisp White Studio` (default daylight clarity), `Warm Paper Editorial` (multi-hour reading comfort), and `Carbon Noir Workbench` (zero-glare dark focus)—every text/surface pair across all 3 themes and 7 whiteboard card tints verified at **WCAG AA ≥ 5.00:1** (63/63 audited pairs).
- **Amp Ink-First White Discipline:** In Crisp White mode, everyday primary actions use high-contrast graphite ink (`{colors.white-ink-primary}`) rather than screaming chromatic fills, reserving each wiki's single brand accent strictly for focus halos, links, selection tints, and landmark CTAs (`<= 10%` viewport).
- **Heptabase Spatial Grammar:** Flat pure-white cards on `#EEEDED` drafting canvas, 7 harmonious pastel card/section/connection tints (Light + Dark), zoom-invariant section labels, organic curved Bezier arrows with inline labels, and detached floating Quick-Look cards.
- **Tactile Game-Feel Micro-Interactions:** `0ms` instant high-frequency switches, Amp `Hold-to-Confirm` charge bar for irreversible actions, OKLCH `Pending Shimmer` for active async runs, `Save-Status Pulse` for silent autosave confirmation, and `Chip Fade Mask` for clean horizontal overflow.
- **Machine-Enforced Quality Floor:** Zero `!important`, zero hover `font-weight` jitter, `100dvh` mobile ergonomics, and mandatory **`Gemini 4 Neon xhigh`** 2× DPR dual-theme + 390px + `break-ui` visual blind review.

## Colors

All colors derive directly from live `heptabase.com` (`#FFFFFF`, `#F7F7F7`, `#EEEDED`, `#2E2E2E`, 7 whiteboard HSL tints) and `ampcode.com` (`#FAFAF8`, `#FCFCFC`, `#0B0D0C`, `#141414`, `#182A1F`, `light-dark()` surfaces), tuned so every single pair passes WCAG AA ≥ 5.00:1.

### Primary (Amp Ink-First Neutral + Per-Wiki Single-Voice Accent Registry)

- **Amp Ink Action (Crisp White Default)** (`{colors.white-ink-primary}` rest · `{colors.amp-ink-hover}` hover · `{colors.white-sheet}` text, 18.42:1): Primary workbench action button in Crisp White mode (matching Amp's `#141414` / `#0c0c0c` crisp monochrome control grammar).
- **Per-Wiki Single Accent Slot** (each repository activates **exactly one** pair for focus halos, active links, selection tints, and hero/landmark actions):
  - **Heptabase Research Blue** (`{colors.research-blue-light}` Light 5.37:1 · `{colors.research-blue-dark}` Dark 7.38:1): Assigned to **`cardo.wiki`** and universal editorial focus rings / hyperlinks / active whiteboard selections.
  - **Deep Pine-Teal** (`{colors.pine-teal-light}` Light 6.01:1 · `{colors.pine-teal-dark}` Dark 10.47:1): Assigned to **`lectio.wiki`** (incremental reading highlights, cloze targets, FSRS memory power rings).
  - **Amp Burnished Ember** (`{colors.amp-ember-light}` Light 5.46:1 · `{colors.amp-ember-dark}` Dark 7.64:1): Assigned to **`clavis.wiki`** and **`norma`** (key custody, active charge progress, primary CTA).
  - **Kuro Pine / Phosphor Emerald** (`{colors.kuro-pine-light}` Light 7.13:1 · `{colors.kuro-pine-dark}` Dark 10.14:1): Assigned to **`animus`** cockpit and live healthy telemetry dots across all wikis.

### Secondary (Heptabase 7-Color Spatial Whiteboard System & Semantic States)

- **Whiteboard Card & Section Pastels — Light (`{colors.white-ink-reading}` ink, 9.81:1–11.38:1 AAA):**
  - Yellow (`{colors.wb-yellow-light}`), Red (`{colors.wb-red-light}`), Blue (`{colors.wb-blue-light}`), Green (`{colors.wb-green-light}`), Orange (`{colors.wb-orange-light}`), Purple (`{colors.wb-purple-light}`), Neutral Grey (`{colors.wb-grey-light}`). Section containers apply 40% alpha tint of the matching card fill with a crisper 1px tinted border; connection arrows default to `{colors.wb-connection-neutral}`.
- **Whiteboard Card & Section Tints — Dark (`{colors.parchment-ink}` ink, 10.05:1–11.63:1 AAA):**
  - Yellow (`{colors.wb-yellow-dark}`), Red (`{colors.wb-red-dark}`), Blue (`{colors.wb-blue-dark}`), Green (`{colors.wb-green-dark}`), Orange (`{colors.wb-orange-dark}`), Purple (`{colors.wb-purple-dark}`).
- **Amp Kuro Forest Wash** (`{colors.kuro-forest}` Dark only, 12.53:1): Organic dark-green structural wash for selected rows, active agent strips, and inline status banners in Dark Mode.
- **Semantic Status:** Caution `{colors.status-warn-light}` / `{colors.status-warn-dark}` · Danger `{colors.status-danger-light}` / `{colors.status-danger-dark}`.

### Neutral (Three-Theme Surface Ladder)

- **Theme 1 — Crisp White Studio (Default Light · Heptabase + Amp White):**
  - Shell `{colors.white-shell}` (Amp `#FAFAF8` page frame) · Workspace Chrome `{colors.white-canvas}` (Heptabase `#F7F7F7` topbar/sidebars) · Drafting Whiteboard `{colors.white-board}` (Heptabase `#EEEDED` infinite canvas) · Elevated/Card/PDF Sheet `{colors.white-sheet}` (`#FFFFFF` pure paper) · Recessed Input `{colors.white-input}` (`#FCFCFC`) · Muted Fill `{colors.white-muted-bg}` (`#EBEBEB`) · Hairlines `{colors.white-border}` / `{colors.white-border-strong}` · Inks `{colors.white-ink-primary}` (18.42:1), `{colors.white-ink-reading}` (13.58:1), `{colors.white-ink-secondary}` (7.00:1), `{colors.white-ink-muted}` (5.00:1 on `#F7F7F7` & `#EEEDED`).
- **Theme 2 — Warm Paper Editorial (Long-Read Light):**
  - Canvas `{colors.paper-canvas}` · Surface `{colors.paper-surface}` · Sheet `{colors.paper-sheet}` · Hairlines `{colors.paper-border}` / `{colors.paper-border-strong}` · Inks `{colors.paper-ink-primary}` (15.29:1), `{colors.paper-ink-secondary}` (7.49:1), `{colors.paper-ink-muted}` (5.57:1).
- **Theme 3 — Carbon Noir Workbench (Dark):**
  - Canvas `{colors.carbon-canvas}` · Whiteboard `{colors.carbon-board}` · Surface `{colors.carbon-surface}` · Sheet `{colors.carbon-sheet}` · Hairlines `{colors.carbon-border}` / `{colors.carbon-border-strong}` · Inks `{colors.parchment-ink}` (16.17:1), `{colors.parchment-secondary}` (9.48:1), `{colors.parchment-muted}` (5.28:1).

### Named Rules

**The Crisp White Separation Rule.** In Crisp White mode, never place a `#FFFFFF` card on a `#FFFFFF` whiteboard without structural separation: always stage `#FFFFFF` cards against `#F7F7F7` workspace chrome or `#EEEDED` drafting canvas with a `1px` hairline border (`rgba(0,0,0,0.08)`).

**The Amp Ink-First Light Rule.** On white themes, default primary workbench buttons to calm graphite ink (`{colors.white-ink-primary}`) instead of painting every toolbar in saturated brand color; let chromatic accents breathe inside focus halos, links, active states, and rare landmark CTAs (`<= 10%` screen area).

**The One Voice Per Wiki Rule.** Never mix two sibling product accents on the same screen. Semantic whiteboard pastel card tints remain low-saturation categorical washes and never compete with the active wiki's focus accent.

## Typography

**Display Font:** `Instrument Sans` / `IBM Plex Sans` with native CJK fallback (`PingFang SC`, `Noto Sans SC`, `sans-serif`)
**UI & Body Font:** `Inter` / `IBM Plex Sans` with system-native fallback (zero blocking external font CDN in local-first mode)
**Long-Form Reading Font (`Read` mode prose only):** `Source Serif 4` / `Iowan Old Style` / `Noto Serif SC` / `Songti SC`
**Code & Telemetry Font:** `Berkeley Mono` / `JetBrains Mono` / `SF Mono` / `ui-monospace`

**Character:** Heptabase's Instrument Sans + Inter brings calm academic authority and crisp card scannability, while Amp's Berkeley Mono + Iowan Old Style / system-ui precision gives code diffs, thread logs, and metrics razor-sharp tabular legibility.

### Hierarchy

- **Display** (`{typography.display}` — 500, `clamp(1.75rem, 3.2vw, 2.5rem)` in apps / up to `5.5rem` on `*.wiki` landing pages, line-height `1.08–1.12`, tracking `-0.03em`): Landing headlines and top document titles.
- **Headline** (`{typography.headline}` — 600, `22px / 1.375rem`, line-height `1.28`, tracking `-0.02em`, `text-wrap: balance`): Workspace headers and major section titles.
- **Title** (`{typography.title}` — 600, `17px / 1.0625rem`, line-height `1.38`, tracking `-0.015em`): Card titles, Quick-Look headings, whiteboard sections, and dialog titles.
- **Body** (`{typography.body}` — 400, `15px / 0.9375rem`, line-height `1.6`, `text-wrap: pretty`): Card body copy, notes, lists, and forms at one consistent scale.
- **Reading Prose** (`{typography.reading}` — 400, `18px / 1.125rem`, line-height `1.72`, measure `65–68ch`): Long-form reading chambers (`lectio.wiki`).
- **Label & Compact UI** (`{typography.label}` — 500, `13px / 0.8125rem`, line-height `1.4`): Controls, nav items, table headers, and metadata (`12px` floor strictly inside dense tables/minimaps; zero `< 12px` text).
- **Mono** (`{typography.mono}` — 400, `13px / 0.8125rem`, line-height `1.5`): Code blocks, diffs, SHAs, ports, latencies, counts, and `<kbd>` shortcuts only.

### Named Rules

**The Three-Size Body Discipline Rule.** Keep operational body views to three clear size steps (`Headline`, `Body`, `Label`, plus `12px` strictly for dense tables). Never invent cluttered intermediate steps.

**The Zero Weight-Shift Rule.** Hover, focus, active, and selected states NEVER mutate `font-weight`. Shift ink contrast, background wash (`rgba(0,0,0,0.04)` light / `rgba(255,255,255,0.05)` dark), or hairline borders instead.

**The Sentence Case & Tabular Numerals Rule.** Zero `text-transform: uppercase` tracked kickers. Enforce `font-variant-numeric: tabular-nums slashed-zero` on all numbers, timers, latencies, page counters (`7 / 10`), and version strings.

## Layout

Operational workbenches (`Operate`) and reading studios (`Read`) open directly onto live content at `y = 0` with zero marketing hero banners. Public `*.wiki` homepages (`Persuade`) use full-width monumental display scale or a live interactive whiteboard/workbench stage rather than generic 50/50 hero splits.

- **Single-Line Compact Topbar (`44px`):** Maximum 4–5 top-level workspaces + global `⌘K` (`Ctrl+O` alias in CLI/thread flows). In split view (e.g., Left PDF `LiquidText_B1_English` + Right Whiteboard `Tool for Thought`), each pane gets its own quiet `40px` pane header separated by a crisp `1px` vertical divider (`{colors.white-border}`).
- **Whiteboard Drafting Viewport:** Occupies `calc(100dvh - 44px)` with single-layer `translate3d + scale` camera transforms, viewport culling, bottom-right compact zoom capsule (`-  [fit]  +`), and **zoom-invariant Section labels** (`transform: scale(calc(1 / var(--board-zoom, 1)))` clamped gracefully so section titles stay legible at `0.2×` overview zoom).
- **Horizontal Overflow Hygiene (Amp `Chip Fade Mask`):** Scrollable tab strips, breadcrumb chains, and inline chip rows apply an edge alpha fade mask (`linear-gradient(to right, black calc(100% - 3rem), transparent)`) instead of raw scrollbars or clipped half-characters.
- **Mobile & Safe-Area Ergonomics (`<= 768px`, verified at `390px`):** `100dvh` everywhere (never `100vh`), `env(safe-area-inset-*)` + native drawer foot clearance (`calc(env(safe-area-inset-bottom) + 64px)`), `16px` input font size, `>= 44×44px` tap targets with `touch-action: manipulation`, `min-width: 0` on all flex/grid children (`scrollWidth <= innerWidth` under `break-ui` 200-char strings), and bottom-sheet drawer collapse for floating Quick-Look windows.

## Elevation & Depth

Adapted directly from Heptabase's real shadow tokens (`--shadow-card`, `--shadow-float`, `--shadow-main`) and Amp's flat-on-canvas discipline:

- **Level 0 — Seated Canvas (`z: 0`, `box-shadow: none`):** Drafting whiteboard (`#EEEDED`), sidebars (`#F7F7F7`), and resting sections.
- **Level 1 — Seated Whiteboard Card (Whisper Contact Only):** `box-shadow: 0 0 0 1px rgba(0,0,0,0.08), 0 2px 4px rgba(0,0,0,0.05)` in Crisp White (`box-shadow: none` + `1px` border in Carbon Noir). On hover, border crisps smoothly to `0 0 0 1px rgba(0,0,0,0.14)` with zero vertical jitter.
- **Level 2 — Sticky Chrome & Drawers (`--z-sticky: 20`, `--z-drawer: 45`):** Topbar hairline on scroll; slide drawers cast a single directional edge shadow.
- **Level 3 — Floating Quick-Look & Dragged Cards (`--z-float: 70–78`):** Earned multi-layer optical lift (`0 0 0 1px rgba(0,0,0,0.06), 0 4px 24px rgba(0,0,0,0.08), inset 0 0.5px 0 hsla(0,0%,100%,0.7)` in White; `0 4px 14px rgba(0,0,0,0.48), 0 20px 52px rgba(0,0,0,0.56), inset 0 1px 0 rgba(236,234,224,0.07)` in Carbon Noir). Active focused floating card tightens its outer ring to `1px` graphite (`#595959` White / `{colors.parchment-secondary}` Dark) or the wiki focus halo.
- **Level 4 — Scrim & Modals (`--z-scrim: 80`, `--z-modal: 85`):** `0 0 0 1px hsla(0,0%,6%,0.05), 0 3px 6px hsla(0,0%,6%,0.1), 0 9px 24px hsla(0,0%,6%,0.2)`; enter from `scale(0.96) + opacity: 0`.
- **Level 5 — Popovers, Selection Bar & Toasts (`--z-popover: 96`, `--z-toast: 120`):** Instantaneous placement above selection or corner anchor.

### Named Rules

**The Earned Elevation & 0.5px Specular Rule.** Resting workspace panels stay completely flat. Only physical paper cards (whisper 2px contact), dragged objects, and floating Quick-Look windows earn optical elevation—topped with a `0.5px` Retina specular inner highlight so white-on-white floating sheets read as crisp physical paper.

## Shapes

Strict concentric corner geometry (`R_outer = R_inner + padding`) balanced between Heptabase's clean `8px` paper cards and Amp's razor-crisp `4px–6px` developer controls:

- **`{rounded.xs}` (`4px`):** `<kbd>` caps, inline code spans, compact icon buttons, Amp hold-to-confirm shell.
- **`{rounded.sm}` (`6px`):** Primary/secondary buttons, inputs, segmented controls, menu rows, inline edge labels.
- **`{rounded.md}` (`8px`):** Whiteboard cards, folded note previews, content blocks, Quick-Look floating editor body.
- **`{rounded.lg}` (`12px`):** Whiteboard Sections (with title perched outside top-left above the box!), Command Palette, modals, mobile bottom sheets.
- **`{rounded.pill}` (`999px`):** `6px` semantic status dots, detached Quick-Look floating mini-toolbar capsule (`💬 ··· ×` / `× Close N`), bottom-right whiteboard zoom capsule (`- [fit] +`), and toggle switches—NEVER static metadata badge clouds.

## Components

All interactions obey **frequency-gated physical motion** and **dual-product micro-interaction craft** (`@media (hover: hover) and (pointer: fine)` wraps all hover states; `@media (prefers-reduced-motion: reduce)` collapses all decorative/kinetic animations to calm opacity/progress):

### Buttons & Amp `Hold-to-Confirm` (Signature)
- **Standard Buttons:** `36px` height, `6px` radius, `scale(0.97)` press damping on `:active`. Crisp White uses `{components.button-ink-white}` (`#141414`) for routine workbench actions and active wiki accent for landmark actions.
- **Amp `Hold-to-Confirm` (Irreversible / Destructive Actions):** Replaces jarring modal popups for delete/reset/publish/deploy actions. Holding pointer or Space/Enter sweeps a smooth `scaleX(var(--hold-progress))` fill across the button with a bright `2px` leading charge edge and subtle `-2.5px / -6deg` icon pull-back; releasing early cancels safely (Coyote Time forgiveness); completing fires a brief crisp flash (`cubic-bezier(0.16, 1, 0.3, 1)`) and executes.

### Whiteboard Cards, Sections & Connections (Heptabase Signature)
- **Whiteboard Card:** `#FFFFFF` (Crisp White) or one of the 7 pastel tints, `8px` radius, `1px` hairline border. Folded cards fade out cleanly at the bottom edge via `--preview-blur` (`linear-gradient(180deg, transparent, var(--card-bg))`) rather than ugly `...` hard clipping.
- **Section Container:** `12px` radius, `1px` tinted border + 40% pastel fill wash. The Section title sits **outside top-left above the box** and counter-scales via `--label-scale: calc(1 / var(--board-zoom, 1))` so zooming out never makes section titles unreadable.
- **Curved Connections:** Smooth cubic Bezier SVG strokes (`1.5px`, `{colors.wb-connection-neutral}` default or 7 semantic colors) with tiny crisp arrowheads and centered plain-text inline labels directly over a subtle background knockout (`放弃的方案`)—no bulky label boxes.
- **Single-Letter Canvas Shortcuts:** `V` Select · `N` New card · `C` Connect · `T` Text · `M` Mind map · `G` Section · `W` Sub-whiteboard · Double-click empty canvas to create card · `Shift+1` Zoom to fit · `Shift+2` Focus selected.

### Editable Quick-Look Pin Stack (Heptabase × Lectio Signature)
- **Detached Top-Right Action Capsule:** Floats cleanly right **above** the top-right edge of the pinned card (`💬 ··· ×` on row 1, `× Close N` batch clear on row 2) so zero internal writing space is sacrificed.
- **Internal Anatomy:** Bold editable title, subtle grey source-backlink strip (`⬑ Earlier research generally shows...` — clicking jumps the underlying pane without closing the pinned card!), inline child-card links with 14px single-stroke icons (`📄 标注`), live inline Markdown/`{{cloze}}` editor, and silent Amp **`Save-Status Pulse`** (`scale(1) → scale(1.18) → scale(1)` over `450ms`) confirming autosave without toast clutter.

### Inputs, Dual Focus Halo & Command Palette
- **Heptabase Dual Focus Halo:** Active inputs and focused cards render `box-shadow: inset 0 0 0 1px var(--accent), 0 0 0 2px color-mix(in srgb, var(--accent) 20%, transparent)`—ultra-sharp, never blurry or clipped.
- **PDF Minimal Footer:** Quiet centered pagination bar (`<  7 / 10  >  [area-crop]`) with zero floating overlay toolbar clutter over text.

### Async & Agent Telemetry (Amp Signature)
- **OKLCH `Pending Shimmer`:** Active AI runs, background syncs, or patch verifications sweep a restrained `skew(-14deg)` OKLCH highlight sheen (`oklch(from var(--accent) calc(l + 0.05) calc(c * 1.9) h)`) across the container edge, finishing with a clean `640ms` exit sweep.
- **Physics `Typing Dots`:** Three subtle dots oscillating asynchronously (`-2.5px` rise via `cubic-bezier(0.2,0.7,0.4,1)` → `+0.3px` settle via `cubic-bezier(0.5,0,0.8,0.4)`).
- **Collapsible Thread / Tool Rows (`Alt+T`):** Quiet `·`-separated Zero-Pill telemetry with `6px` semantic dot, expandable inline diffs with clean `+`/`-` washes, and `Esc Esc` double-escape interrupt.

### Browser-Native Surfaces
- **`::selection`:** Heptabase crisp translucent selection (`rgba(75, 155, 230, 0.28)` in White/Paper; 26% active accent in Dark).
- **`caret-color`:** Active wiki accent; thin `6px` scrollbars matching `#D3D1CC` (White/Paper) or `{colors.carbon-border-strong}` (Dark); `text-underline-offset: 3px`.

## Do's and Don'ts

### Do:
- **Do** support all three themes (`Crisp White Studio` default Light, `Warm Paper Editorial` reading Light, `Carbon Noir Workbench` Dark) via clean semantic tokens (`light-dark()` / `[data-theme]`) with **zero** hardcoded hexes in component CSS.
- **Do** use pure `#FFFFFF` cards against `#F7F7F7` chrome and `#EEEDED` drafting canvas in Crisp White mode, paired with Amp's `#141414` ink primary buttons for routine workbench actions.
- **Do** apply Heptabase's zoom-invariant section labels (`--label-scale`), bottom preview fade (`--preview-blur`), `0.5px` Retina specular highlight on lifted white floats, and dual focus halo (`inset 1px + 2px aura`).
- **Do** apply Amp's `Hold-to-Confirm` for high-consequence destructive actions, `Save-Status Pulse` for silent autosave feedback, OKLCH `Pending Shimmer` for active async work, and `Chip Fade Mask` on horizontally scrolling strips.
- **Do** verify every UI milestone with 2× DPR real-browser screenshots across **Crisp White + Warm Paper + Carbon Noir**, **1440px Desktop + 390px Mobile**, and `break-ui` stress fixtures—blind-reviewed strictly by **`Gemini 4 Neon xhigh`** (or `Gemini 4 Carbon high`).

### Don't:
- **Don't** flatten Crisp White mode into muddy dark beige or leave pure `#FFFFFF` cards floating invisibly on pure `#FFFFFF` canvas without hairline contrast.
- **Don't** paint every button on a white workbench in loud brand orange/blue—follow Amp's monochrome-ink button restraint and keep chromatic accent `<= 10%` of viewport.
- **Don't** use `ALL CAPS` eyebrow kickers, decorative `01 / 02` prefixes, static metadata pill badge soup, nested card-in-card cages, one-sided thick accent bars on rounded cards, gradient text, emoji icons, `!important`, `transition: all`, hover `font-weight` mutations, or `< 12px` body text.
- **Don't** use `100vh` (use `100dvh`), unguarded `:hover` rules on touch screens, or `< 44×44px` mobile tap targets.
- **Don't** allow low-tier fast models (`Hydrogen` / `flash` / `lite` / `mini` / `haiku`) to perform visual design direction or final UI aesthetic blind review.
