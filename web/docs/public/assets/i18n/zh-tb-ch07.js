/**
 * Textbook Chapter 7 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh07 = Object.freeze({
  "tb.ch07.kicker": "第 07 章 · 第三篇：四端原生与移动工程",
  "tb.ch07.lead":
    "拆解 Animus 如何基于同一份跨语言黄金契约，打造零 CGO 的 macOS MyGo Metal 桌面端、原生 Kotlin + Jetpack Compose 安卓客户端与仅 **74.94 KiB** 的 Cloudflare 边缘控制平面——并全面落地匀速语义流式渲染、智能粘性滚动、3 层渐进披露与 90/10 零胶囊克制美学。",
  "tb.ch07.m1": "MyGo Metal 零 CGO",
  "tb.ch07.m2": "Android Compose M3",
  "tb.ch07.m3": "74.94 KiB 边缘 SPA",

  "tb.ch07.h2.platforms": "7.1 四端统一工程架构与跨语言黄金契约",
  "tb.ch07.plat.p1":
    "自主智能体工作横跨笔记本、移动手机、无头 Linux 服务器与浏览器。Animus 拒绝臃肿的 200 MB Electron 壳，而是为四端分别采用原生轻量栈，并借由共享**黄金契约夹具**（`contracts/golden/*.json`）锁定 Rust、Go、Kotlin 与 TypeScript 的完全一致语义：",
  "tb.ch07.fig1": "图 7.1 — 四端原生/边缘客户端汇聚于统一黄金契约总线与流式交互管线。",
  "tb.ch07.svg.p1": "零 CGO · Animus.app",
  "tb.ch07.svg.p2": "原生 Animus.apk",
  "tb.ch07.svg.p3": "Workers + SQLite DO",
  "tb.ch07.svg.p4": "animus + animus-hook",
  "tb.ch07.svg.bus": "跨语言黄金契约 SSOT（Rust · Go · Kotlin · TS）与 DaemonStreamEvent 总线",
  "tb.ch07.svg.u1k": "流式阅读人体工学",
  "tb.ch07.svg.u1t": "rAF 匀速流式 + 智能粘性滚动",
  "tb.ch07.svg.u1s": "用户一上滑即刻让权绝不抢滚",
  "tb.ch07.svg.u2k": "3 层渐进式信息披露",
  "tb.ch07.svg.u2t": "单行摘要 → 工具组 → 按需 Diff",
  "tb.ch07.svg.u2s": "杜绝原始 JSON 工具刷屏",
  "tb.ch07.svg.u3k": "视觉克制与秩序",
  "tb.ch07.svg.u3t": "90/10 中性秩序 · 零胶囊铁律",
  "tb.ch07.svg.u3s": "减负左侧栏 + 4 面板右侧检查器",

  "tb.ch07.tbl.surf": "客户端平面",
  "tb.ch07.tbl.stack": "原生技术栈与产物",
  "tb.ch07.tbl.arch": "核心工程不变量",
  "tb.ch07.r1.name": "macOS Apple Silicon 桌面端",
  "tb.ch07.r1.desc":
    "强制 `CGO_ENABLED=0`（门禁 4）、纯视图文件零 `go func()`、色彩集中管理于 `theme.go`、Zed 级原生 `editor.DiffView`、内嵌 `Untrusted` 沙箱 WebView 及 `codesign --verify --deep --strict` 严格验签。",
  "tb.ch07.r2.name": "Android 原生移动端",
  "tb.ch07.r2.desc":
    "覆盖 API 26–35、Gradle 双通道 Flavor（`wiki.veritas.animus` / `.dev`）、`kotlinx.serialization` 对齐黄金契约、OkHttp SSE 流式消费、底部 4 主页（对话 · 多中心场 · 上下文 · 设置）与运行期无刷新中英切换。",
  "tb.ch07.r3.name": "Cloudflare 边缘控制平面",
  "tb.ch07.r3.desc":
    "零重型框架、动态懒加载 `import(\"./zh-CN.js\")`、WebSocket 休眠零唤醒保活（`setWebSocketAutoResponse`）、零源隔离 Tier 2 iframe 沙箱（严禁 `allow-same-origin`）与中继盲 NSRP 路由。",
  "tb.ch07.r4.name": "Linux / macOS 多合一内核",
  "tb.ch07.r4.desc": "`animus` + `animus-daemon -> animus` + `1.36 ms` `animus-hook`，同时服务本地 UDS 客户端与出站 WSS 中继隧道。",

  "tb.ch07.h2.stream": "7.2 匀速语义流式渲染与智能粘性滚动",
  "tb.ch07.str.p1":
    "收到网络碎片就无节制重排 DOM 或画布会引发帧率抖动，而在流式输出期间粗暴锁定 `scrollTop = scrollHeight` 则会在用户上滑查阅历史代码时疯狂拉回底部。Animus 在四端实施统一交互协议：",
  "tb.ch07.def1.lbl": "定义 7.1",
  "tb.ch07.def1.title": "匀速语义流式渲染（Paced Semantic Streaming）与智能粘性滚动",
  "tb.ch07.def1.p1":
    "客户端通过帧级节流合并器（Web 端 `requestAnimationFrame`、Android Compose `StateFlow` 帧批处理、MyGo Metal 垂直同步）消费强类型 `DaemonStreamEvent`（`thinking_delta`、`thinking_summary`、`tool_activity_group`、`text_delta`、`gen_ui_card`、`gen_ui_widget`），自动跟随严格遵守二态机：",
  "tb.ch07.def1.li1": "**贴底锚定态（`sticky = true`）**：当视口停留在底边阈值内，新增流式内容平滑跟随。",
  "tb.ch07.def1.li2": "**用户接管态（`sticky = false`）**：用户任何上滑滚轮、触控拖拽或滚动条操作瞬间立即让权绝不抢滚，同时浮现克制的居中「回到底部」微按钮直至用户主动返回底部。",

  "tb.ch07.h2.disclosure": "7.3 三层渐进式思考与工具活动披露",
  "tb.ch07.dis.p1":
    "将原始 JSON 工具入参和数千字思维链直接倾倒在主对话流中，无论在 1440px 桌面还是 390px 手机上都会摧毁可读性。Animus 在三端统一 3 层渐进披露语法：",
  "tb.ch07.dis.li1":
    "**第 1 层 — 环境单行思考摘要**：推理中实时显示耗时与 `phase_label`，结束后按 `UiPreferences.thinkingDisplay` 自动收敛（默认 `auto_collapse` 折叠为单行摘要，亦可切换 `always_hide` 或 `always_expand`）。",
  "tb.ch07.dis.li2":
    "**第 2 层 — 语义工具活动组（`ToolActivityGroup`）**：将连续工具调用折叠为单条高信噪比分组行，清晰标注语义分类（`read`/`edit`/`exec`/`test`/`search`/`mesh`）、完成进度与总耗时。",
  "tb.ch07.dis.li3":
    "**第 3 层 — 按需单步详情抽屉**：点击任一步骤仅在右侧检查器或展开抽屉中查看目标路径、退出码与统一 Diff，绝不撑爆主对话列。",

  "tb.ch07.h2.aesthetic": "7.4 90/10 中性色秩序、零胶囊铁律与双侧栏信息架构",
  "tb.ch07.thm1.lbl": "不变量 7.1 · 审美与可访问性",
  "tb.ch07.thm1.title": "90/10 克制秩序、零胶囊与 Tier 2 零源隔离",
  "tb.ch07.thm1.p1": "全系界面共享 Obsidian Dark（`#090a0d`/`#111318`）与 Warm Porcelain Light（`#f7f6f3`/`#ffffff`）双主题：",
  "tb.ch07.thm1.li1": "**90/10 中性层级**：≥ 90% 画面保持宁静高对比中性底面与 `1px` 细线，≤ 10% 使用有明确语义的主强调色（浅色 `#0369a1` / 深色 `#38bdf8`，WCAG AA ≥ 4.5:1）。",
  "tb.ch07.thm1.li2": "**零胶囊铁律（Zero-Pill）**：严禁彩色圆角标签云堆砌；元信息统一采用等宽 `tabular-nums`、`6px` 语义状态点与细线分隔。",
  "tb.ch07.thm1.li3": "**双侧栏信息架构**：左侧栏彻底减负只留工作区导航，右侧配备可折叠 4 面板检查器（上下文与预算 · 工具与 Diff · 多中心场与 Mesh · 审批与门禁），在 Android 映射为 4 底部主标签、在 390px Web 端优雅折入抽屉。",
  "tb.ch07.thm1.li4":
    "**Tier 2 零源沙箱**：交互 HTML 微应用严格运行于 `sandbox=\"allow-scripts\"`（绝不含 `allow-same-origin`，由门禁 5a 机检锁定），轨迹中仅落盘 `UiArtifactRef { ui_artifact_id, summary, content_sha256 }`。",

  "tb.ch07.ex1.lbl": "演算案例 7.1",
  "tb.ch07.ex1.title": "按需双语水合与 74.94 KiB 前端包体积预算核算",
  "tb.ch07.ex1.p1": "剖析 `app.animus.wiki` 与 `animus.wiki` 如何在严控字节预算的同时实现首帧零英→中 FOUC：",
  "tb.ch07.ex1.li1":
    "**Web 控制台 SPA**：首屏核心 JS + CSS 总计仅 **74.94 KiB**；中文词库严格经动态 `import(\"./zh-CN.js\")` 按需拉取，并由 `i18n-parity.test.ts` 自动化强制校验。",
  "tb.ch07.ex1.li2":
    "**教科书官网**：同步 `boot.js` 在首帧绘制前即解析主题与语言，并仅 modulepreload 当前页所需的 2–3 个微分子词库（`zh-common.js` + 当前章），纯 DOM API 安全渲染 `<code>` 与 `<strong>`，零原始 HTML 字符串注入。",
  "codebar.tbCh07Android": "kotlin（android/app/build.gradle.kts 中的双通道 productFlavors 配置）",

  "tb.ch07.tk1": "macOS MyGo Metal、Android Jetpack Compose、Cloudflare 边缘 SPA（`74.94 KiB`）与 Rust CLI 四端共享单一黄金契约。",
  "tb.ch07.tk2": "匀速语义流式渲染、智能粘性滚动与 3 层渐进式披露让长回合推理始终清晰不躁动。",
  "tb.ch07.tk3": "90/10 中性秩序、零胶囊铁律、按需双语零 FOUC 与 Tier 2 零源沙箱在桌面、移动与 Web 端保持一致水准。",
});
