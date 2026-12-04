/**
 * On-demand Simplified Chinese (zh-CN) catalog for `animus.wiki` documentation portal.
 * Loaded lazily via dynamic `import("./i18n-zh.js")` only when Chinese is active.
 */

export const docsZh = Object.freeze({
  "nav.overview": "概览",
  "nav.noema": "NOEMA",
  "nav.architecture": "架构",
  "nav.channels": "双通道隔离",
  "nav.a2a": "A2A 中继",
  "nav.security": "安全模型",
  "nav.releases": "版本发布",
  "nav.console": "打开控制台",
  "nav.theme": "主题",
  "nav.menu": "菜单",
  "sidebar.docs": "技术文档",
  "sidebar.links": "相关链接",
  "sidebar.consoleLink": "Web 控制面（app.animus.wiki）",
  "sidebar.releasesLink": "GitHub 发布页",
  "sidebar.repoLink": "开源仓库",
  "footer.tagline": "Animus — 自演进生成式界面与跨主机多智能体运行时（MIT OR Apache-2.0）",
  "footer.releases": "版本发布",

  "hero.kicker": "开源项目 · MIT OR Apache-2.0 · v0.3.0 · Project NOEMA 与 A2A v1.0.1",
  "hero.h1": "自演进生成式界面与跨主机多智能体协作运行时",
  "hero.lead":
    "Animus 将内存安全（#![forbid(unsafe_code)]）的 Rust 控制守护进程、Multi-ACP 多提供商统一调度（Antigravity、Claude Code、Codex、Pi、OpenCode）、四层认知记忆架构、带零停机热更新的四层门禁自主 Self-PR、零 CGO 的 MyGo 原生 GPU 桌面壳，以及零公网端口的 Cloudflare Workers + Durable Objects 移动与桌面协同控制面融为一体。",
  "hero.ctaInstall": "安装最新稳定版",
  "hero.ctaNoema": "了解 Project NOEMA",
  "hero.ctaArch": "探索系统架构",
  "hero.ctaConsole": "打开控制台",

  "sec.topology": "端到端多主机协作拓扑",
  "sec.highlights": "核心架构能力",
  "sec.quickstart": "快速开始",

  "card.acp.title": "Multi-ACP 统一运行时引擎",
  "card.acp.desc":
    "统一的 ACP 会话适配层，原生支持 Antigravity（严格遵守 forbid_custom_agent_flag = true）、Claude Code、Codex、Pi、OpenCode 及自定义运行时，并输出标准化能力清单。",
  "card.mesh.title": "跨主机多智能体协作网络",
  "card.mesh.desc":
    "通过 MyGo 桌面壳或移动端（390px）app.animus.wiki 控制台统一调度全部已接入主机与智能体，基于出站休眠 WebSocket 实时下发对话、引导、中断与分叉指令。",
  "card.memory.title": "四层认知记忆架构",
  "card.memory.desc":
    "具备 KV 缓存前缀稳定性的工作记忆帧（<= 3072B）、症状→根因→不变量因果记忆图、L0/L1/L2 渐进式技能索引，以及带跨机提升机制的效用半衰期衰减。",
  "card.selfpr.title": "四层门禁自演进与零停机热更新",
  "card.selfpr.desc":
    "自动诊断缺陷并在隔离 git worktree 中修复，依次通过隐私扫描、11 项架构门禁、契约测试与影子回放四层校验，经人工签名审批后原子完成零停机热更新。",
  "card.genui.title": "分级生成式界面与上下文工程",
  "card.genui.desc":
    "Tier 1 原生声明式卡片（7 种强类型组件，零 XSS）、Tier 2 零源隔离沙箱交互视图，以及基于工作上下文外部化与平滑接力的长周期上下文可靠性保障。",
  "card.release.title": "多合一定位分发与双通道隔离",
  "card.release.desc":
    "精简多合一主程序与独立 <2ms 生命周期钩子，提供 zstd -19 与 tar.gz 发行包及 CycloneDX SBOM，并强制执行 dev 与 stable 双通道物理隔离。",

  "qs.macos.title": "macOS 稳定版一键安装（Apple Silicon）",
  "qs.macos.desc":
    "下载经 SHA256SUMS 校验的官方 GitHub Release 发行包，保留上一版本 Animus.prev.app，支持单命令原子回滚。",
  "qs.cf.title": "Cloudflare 自托管文档与中继服务",
  "qs.cf.desc":
    "仓库零个人配置污染。通过 scripts/deploy-cf.mjs 在部署时动态绑定你的自定义域名与 Zero Trust 访问策略。",

  "noema.h1": "Project NOEMA — 第一性原理架构",
  "noema.lead":
    "NOEMA 是 Animus 面向多活自主协作的第一性原理架构：将智能体运行时建模为跨越任意数量并行工作单元（Loci）的连续认知场，通过有丝分裂（Living Mitosis）实现零停机热升级，并由中继盲端到端加密协议全程保护。",
  "noema.h2.field": "1. 多中心场哲学与流动主权",
  "noema.h2.loci": "2. 无上限并行工作单元与离线谱系授权",
  "noema.h2.mitosis": "3. Living Mitosis — 零停机影子接管热升级",
  "noema.h2.cipher": "4. NOEMA-CIPHER v1 — 中继盲端到端认知加密",
  "noema.h2.api": "5. NOEMA 中继与控制面接口",

  "arch.h1": "Animus 系统架构",
  "arch.lead":
    "Animus 将持久执行层、上下文工程、原生 GPU 桌面渲染与跨主机多智能体联邦清晰解耦，兼顾安全隔离与极致交互效率。",
  "arch.h2.harness": "1. Harness² 双速自演进（c1..c8）",
  "arch.h2.freehand": "2. 长周期上下文工程",
  "arch.h2.acp": "3. Multi-ACP 统一引擎与双平面 MCP",
  "arch.h2.memory": "4. AI 原生四层认知记忆网络",
  "arch.h2.selfpr": "5. 自主反思、四层门禁 Self-PR 与零停机热更新",
  "arch.h2.genui": "6. 分级生成式界面与 MyGo 零 CGO 原生桌面壳",

  "channels.h1": "双通道物理隔离规范（dev 与 stable）",
  "channels.lead":
    "Animus 在同一台主机上对开发验证（dev）与日常稳定生产（stable）强制实施物理隔离，启动时由 ChannelSpec::ensure_isolated 阻断任何跨通道污染。",
  "channels.h2.dev": "远端 Linux dev 通道开发工作流",
  "channels.h2.promo": "单向稳定版晋升策略",

  "a2a.h1": "Google A2A v1.0.1 与自托管 app.animus.wiki",
  "a2a.lead":
    "Animus 在 Rust 协议库与 Cloudflare Workers 中继控制面中完整实现稳定的 Google A2A v1.0.1 规范（A2A-Version: 1.0）。",
  "a2a.h2.wire": "1. A2A v1.0.1 协议端点",
  "a2a.h2.mesh": "2. 跨主机多智能体协同控制端点",
  "a2a.h2.nat": "3. 基于 WebSocket 休眠的零端口内网穿透",
  "a2a.h2.selfhost": "4. 自托管与 Cloudflare Zero Trust 部署",

  "sec.h1": "安全架构与 Varlock 凭据代理模型",
  "sec.lead":
    "Animus 遵循严格的纵深防御与互不信任原则：单一受影响组件（无论是提示词、不可信交互组件还是中继边缘令牌）都无法静默外泄凭据或绕过审批执行生产变更。",
  "sec.h2.varlock": "1. Varlock 占位符凭据代理（@secret:<name>）",
  "sec.h2.relay": "2. Cloudflare 中继五层安全防线",
  "sec.h2.gates": "3. 公开仓库三道防泄漏门禁与供应链加固",

  "rel.h1": "版本发布、安装与原子回滚",
  "rel.lead":
    "所有官方 stable 稳定版二进制与 macOS 应用包均严格构建自 main 祖先语义化标签（vX.Y.Z），并随附 SHA256SUMS 校验清单发布在 GitHub Releases。",
  "rel.ctaBrowse": "浏览 GitHub Releases",
  "rel.ctaLatest": "获取最新稳定版",
  "rel.h2.artifacts": "发行产物清单（多合一主程序 + zstd -19 + CycloneDX SBOM）",
  "rel.h2.macos": "macOS Apple Silicon — 一键安装与原子回滚",
  "rel.h2.linux": "Linux（x86_64 / aarch64）— 校验安装与快速回滚",

  "notfound.h1": "未找到文档页面",
  "notfound.lead": "你访问的路径在 animus.wiki 上不存在。可返回首页或直接浏览以下技术规范。",
  "notfound.home": "返回首页",
  "notfound.ctaNoema": "NOEMA 架构",
  "notfound.ctaArch": "系统架构",
  "notfound.ctaA2a": "A2A v1.0.1 指南",
  "notfound.ctaReleases": "版本与安装",

  "copy.label": "复制",
  "copy.done": "已复制",
});
