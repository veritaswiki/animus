/**
 * Textbook Chapter 7 (`/textbook/ch07/`):
 * Four-Platform Native & Mobile Engineering Systems.
 */
import {
  codeBlock,
  tbChapterHeader,
  tbDef,
  tbDiagram,
  tbExample,
  tbTakeaways,
  tbTheorem,
} from "../helpers.mjs";
import { CH07_SVG } from "./diagrams-p2.mjs";

export function createCh07Page() {
  return {
    outPath: "textbook/ch07/index.html",
    title: "Chapter 7: Four-Platform Native & Mobile Engineering — Animus Textbook",
    titleI18nKey: "page.title.tbCh07",
    description:
      "Zero-CGO MyGo Metal GPU macOS shell (Animus.app), native Kotlin + Jetpack Compose Android client (Animus.apk), Cloudflare Workers/DO edge control plane (74.94 KiB SPA), paced semantic streaming, Smart Sticky Scroll, 3-layer thinking/tool disclosure, and 90/10 Zero-Pill UI architecture.",
    activeHref: "/textbook/ch07/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch07",
    i18nChunk: "tb-ch07",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch07.kicker",
        kickerEn: "CHAPTER 07 · PART III: FOUR-PLATFORM CLIENT ENGINEERING",
        titleKey: "tb.ch07.title",
        titleEn: "Four-Platform Native &amp; Mobile Engineering Systems",
        leadKey: "tb.ch07.lead",
        leadEn:
          "How Animus delivers native Metal GPU desktop, native Kotlin Jetpack Compose Android, and a <strong>74.94 KiB</strong> Cloudflare edge control plane from one cross-language Golden Contract—uniting paced semantic streaming, Smart Sticky Scroll, 3-layer disclosure, and 90/10 Zero-Pill restraint.",
        meta: [
          { key: "tb.ch07.m1", html: "MyGo Metal Zero-CGO" },
          { key: "tb.ch07.m2", html: "Android Compose M3" },
          { key: "tb.ch07.m3", html: "74.94 KiB Edge SPA" },
        ],
      })}

      <h2 id="four-platforms" data-docs-i18n="tb.ch07.h2.platforms">7.1 Unified Four-Platform Architecture</h2>
      <p data-docs-i18n="tb.ch07.plat.p1">
        Autonomous work happens across laptops, phones in transit, headless Linux servers, and browsers. Rather than shipping bloated 200 MB Electron wrappers, Animus crafts each surface natively while locking JSON serialization across Rust, Go, Kotlin, and TypeScript via shared <strong>Golden Contract fixtures</strong> (<code>contracts/golden/*.json</code>):
      </p>
      ${tbDiagram("tb.ch07.fig1", "Figure 7.1 — Four native/edge platforms converging on shared Golden Contracts and the uniform streaming UX pipeline.", CH07_SVG)}
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch07.tbl.surf">Platform Surface</th>
              <th data-docs-i18n="tb.ch07.tbl.stack">Native Stack &amp; Artifact</th>
              <th data-docs-i18n="tb.ch07.tbl.arch">Key Engineering Invariants</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td><strong data-docs-i18n="tb.ch07.r1.name">macOS Apple Silicon</strong></td>
              <td>Go + MyGo Metal GPU (<code>Animus.app</code>)</td>
              <td data-docs-i18n="tb.ch07.r1.desc">Strict <code>CGO_ENABLED=0</code> (Gate 4), pure view files with <code>0 go func()</code>, centralized <code>theme.go</code> palette, native <code>editor.DiffView</code>, embedded <code>Untrusted</code> WebView, and <code>codesign --verify --deep --strict</code>.</td>
            </tr>
            <tr>
              <td><strong data-docs-i18n="tb.ch07.r2.name">Android Native Mobile</strong></td>
              <td>Kotlin + Jetpack Compose M3 (<code>Animus.apk</code>)</td>
              <td data-docs-i18n="tb.ch07.r2.desc">API 26–35, dual Gradle flavors (<code>wiki.veritas.animus</code> / <code>.dev</code>), <code>kotlinx.serialization</code> Golden Contracts, OkHttp SSE streaming, 4 bottom tabs (Chat · Field · Context · Settings), and runtime zh-CN / en toggle.</td>
            </tr>
            <tr>
              <td><strong data-docs-i18n="tb.ch07.r3.name">Cloudflare Edge Control Plane</strong></td>
              <td>Workers + SQLite DO + Vanilla ES SPA (<code>74.94 KiB</code>)</td>
              <td data-docs-i18n="tb.ch07.r3.desc">Zero framework bloat, lazy dynamic <code>import("./zh-CN.js")</code>, WebSocket Hibernation (<code>setWebSocketAutoResponse</code>), null-origin Tier 2 iframe sandbox (zero <code>allow-same-origin</code>), and relay-blind NSRP routing.</td>
            </tr>
            <tr>
              <td><strong data-docs-i18n="tb.ch07.r4.name">Linux / macOS CLI Kernel</strong></td>
              <td>Route A Multicall Rust (<code>2.62 MiB</code> zstd)</td>
              <td data-docs-i18n="tb.ch07.r4.desc"><code>animus</code> + <code>animus-daemon -&gt; animus</code> + <code>1.36 ms</code> <code>animus-hook</code>, serving both local UDS clients and outbound WSS relay tunnels.</td>
            </tr>
          </tbody>
        </table>
      </div>

      <h2 id="streaming-ergonomics" data-docs-i18n="tb.ch07.h2.stream">7.2 Paced Semantic Streaming &amp; Smart Sticky Scroll</h2>
      <p data-docs-i18n="tb.ch07.str.p1">
        Streaming tokens directly into DOM or canvas layouts on every raw socket chunk causes frame jitter and layout thrash—while forcing <code>scrollTop = scrollHeight</code> hijacks the viewport whenever the human tries to scroll up and inspect earlier code.
      </p>
      ${tbDef(
        "tb.ch07.def1.lbl",
        "DEFINITION 7.1",
        "tb.ch07.def1.title",
        "Paced Semantic Streaming &amp; Smart Sticky Scroll State Machine",
        `<p data-docs-i18n="tb.ch07.def1.p1">Clients consume typed <code>DaemonStreamEvent</code> frames (<code>thinking_delta</code>, <code>thinking_summary</code>, <code>tool_activity_group</code>, <code>text_delta</code>, <code>gen_ui_card</code>, <code>gen_ui_widget</code>) through a bounded frame-paced coalescer (<code>requestAnimationFrame</code> on Web, Compose <code>StateFlow</code> frame batching on Android, Metal frame sync on MyGo). Auto-follow obeys a 2-state lock:</p>
        <ul>
          <li data-docs-i18n="tb.ch07.def1.li1"><strong>Anchored (<code>sticky = true</code>)</strong>: While the viewport rests within threshold distance of the bottom edge, incoming chunks advance smoothly.</li>
          <li data-docs-i18n="tb.ch07.def1.li2"><strong>User-Yielded (<code>sticky = false</code>)</strong>: The instant any upward wheel, touch drag, or scrollbar gesture occurs, auto-scroll yields immediately and NEVER fights the user; a subtle centered "Jump to latest" affordance appears until the user returns to bottom.</li>
        </ul>`,
      )}

      <h2 id="three-layer-disclosure" data-docs-i18n="tb.ch07.h2.disclosure">7.3 Three-Layer Progressive Thinking &amp; Tool Disclosure</h2>
      <p data-docs-i18n="tb.ch07.dis.p1">
        Dumping raw JSON tool payloads and 4,000-word chain-of-thought traces inline makes transcripts unreadable on both 1440px monitors and 390px phones. Animus standardizes a 3-layer progressive disclosure grammar across macOS, Android, and Web:
      </p>
      <ol>
        <li data-docs-i18n="tb.ch07.dis.li1"><strong>Layer 1 — Ambient One-Line Reasoning Summary</strong>: Streams live with elapsed timer and <code>phase_label</code>; upon completion respects <code>UiPreferences.thinkingDisplay</code> (<code>auto_collapse</code> default single summary line, <code>always_hide</code>, or <code>always_expand</code>).</li>
        <li data-docs-i18n="tb.ch07.dis.li2"><strong>Layer 2 — Grouped Semantic Tool Timeline (<code>ToolActivityGroup</code>)</strong>: Coalesces consecutive tool invocations into a single scannable row showing semantic category (<code>read</code> / <code>edit</code> / <code>exec</code> / <code>test</code> / <code>search</code> / <code>mesh</code>), <code>completed / total</code>, and total duration.</li>
        <li data-docs-i18n="tb.ch07.dis.li3"><strong>Layer 3 — On-Demand Step Detail Drawer</strong>: Clicking or tapping any step opens its target path, exit code, and unified diff inside the right inspector or expandable sheet without bloating the primary narrative stream.</li>
      </ol>

      <h2 id="aesthetic-order" data-docs-i18n="tb.ch07.h2.aesthetic">7.4 90/10 Neutral Order, Zero-Pill Iron Law &amp; Dual-Sidebar IA</h2>
      ${tbTheorem(
        "tb.ch07.thm1.lbl",
        "INVARIANT 7.1 · CRAFT & ACCESSIBILITY",
        "tb.ch07.thm1.title",
        "90/10 Restraint, Zero-Pill Cleanliness &amp; Tier 2 Null-Origin Isolation",
        `<p data-docs-i18n="tb.ch07.thm1.p1">Across all visual surfaces (Obsidian Dark <code>#090a0d</code>/<code>#111318</code> + Warm Porcelain Light <code>#f7f6f3</code>/<code>#ffffff</code>):</p>
        <ul>
          <li data-docs-i18n="tb.ch07.thm1.li1"><strong>90/10 Neutral Hierarchy</strong>: &ge; 90% of pixels stay calm neutral canvas, surface, and <code>1px</code> hairlines; &le; 10% carry purposeful semantic accent (<code>#0369a1</code> light / <code>#38bdf8</code> dark, WCAG AA &ge; 4.5:1).</li>
          <li data-docs-i18n="tb.ch07.thm1.li2"><strong>Zero-Pill Iron Law</strong>: Decorative rounded pill clouds are forbidden; metadata uses crisp <code>tabular-nums</code> monospace, <code>6px</code> status dots, and hairline dividers.</li>
          <li data-docs-i18n="tb.ch07.thm1.li3"><strong>Dual-Sidebar Information Architecture</strong>: A de-cluttered left workspace navigation rail paired with a collapsible 4-panel right inspector (Context &amp; Budget · Tools &amp; Diffs · Field &amp; Mesh · Approvals &amp; Gates), collapsing seamlessly into bottom tabs on Android and drawers on 390px mobile.</li>
          <li data-docs-i18n="tb.ch07.thm1.li4"><strong>Tier 2 Null-Origin Sandbox</strong>: Interactive HTML widgets render strictly inside <code>sandbox="allow-scripts"</code> (NEVER <code>allow-same-origin</code>, enforced by Architecture Gate 5a) and persist only <code>UiArtifactRef { ui_artifact_id, summary, content_sha256 }</code>.</li>
        </ul>`,
      )}

      ${tbExample(
        "tb.ch07.ex1.lbl",
        "WORKED EXAMPLE 7.1",
        "tb.ch07.ex1.title",
        "On-Demand Bilingual Hydration & 74.94 KiB Bundle Budget Accounting",
        `<p data-docs-i18n="tb.ch07.ex1.p1">Inspect how <code>app.animus.wiki</code> and <code>animus.wiki</code> achieve instant paint with zero English-to-Chinese FOUC while staying under strict byte budgets:</p>
        <ul>
          <li data-docs-i18n="tb.ch07.ex1.li1"><strong>Web Console SPA</strong>: Total initial critical JS + CSS stays at <strong>74.94 KiB</strong>; <code>zh-CN.js</code> is loaded strictly via dynamic <code>import("./zh-CN.js")</code> only when Chinese is active, verified automatically by <code>i18n-parity.test.ts</code>.</li>
          <li data-docs-i18n="tb.ch07.ex1.li2"><strong>Textbook Portal</strong>: Synchronous <code>boot.js</code> resolves theme + locale before first paint and modulepreloads only 2–3 tiny page-scoped Chinese chunks (<code>zh-common.js</code> + current chapter), rendering rich <code>&lt;code&gt;</code> and <code>&lt;strong&gt;</code> purely via DOM APIs with zero raw HTML string injection.</li>
        </ul>`,
      )}

      ${codeBlock("kotlin (Android Compose dual-channel productFlavors in android/app/build.gradle.kts)", `productFlavors {
    create("stable") {
        dimension = "channel"
        applicationId = "wiki.veritas.animus"
        resValue("string", "app_name", "Animus")
        buildConfigField("String", "ANIMUS_CHANNEL", "\\"stable\\"")
    }
    create("dev") {
        dimension = "channel"
        applicationId = "wiki.veritas.animus.dev"
        resValue("string", "app_name", "Animus Dev")
        buildConfigField("String", "ANIMUS_CHANNEL", "\\"dev\\"")
    }
}`, "codebar.tbCh07Android")}

      ${tbTakeaways([
        { key: "tb.ch07.tk1", html: "Four native/edge surfaces—macOS MyGo Metal, Android Jetpack Compose, Cloudflare Edge SPA (<code>74.94 KiB</code>), and Rust CLI—share one Golden Contract SSOT." },
        { key: "tb.ch07.tk2", html: "Paced semantic streaming, Smart Sticky Scroll, and 3-layer progressive disclosure keep long autonomous turns calm and scannable." },
        { key: "tb.ch07.tk3", html: "90/10 neutral restraint, Zero-Pill discipline, lazy bilingual i18n, and null-origin Tier 2 sandboxes hold equally on desktop, mobile, and web." },
      ])}
    `,
  };
}
