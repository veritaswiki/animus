/**
 * Flagship Official Homepage zh-CN catalog (Hero, Metrics Band, 4-Platform Matrix,
 * 8-Chapter Textbook Syllabus, Panoramic Topology SVG, Architectural Pillars, Quick Start).
 */
export const zhHome = Object.freeze({
  "hero.kicker": "Animus 开源运行时 (MIT / Apache-2.0) — v0.7.1",
  "hero.h1": "Animus：自进化多中心自主智能运行时",
  "hero.lead":
    "**Animus** 将内存安全（`#![forbid(unsafe_code)]`）的 **Rust** 控制内核、支持零停机**活体有丝分裂（Living Mitosis）**的 **Animus 多中心场**、**Animus 主权加密**（NSRP v1 / `noema-cipher/v1`）中继盲端到端加密、**四层认知记忆织物**、原生 **macOS** 与 **Android** 客户端，以及零公网端口的 **Cloudflare Workers** 边缘控制平面融为一体。",
  "hero.ctaTextbook": "阅读教科书全书",
  "hero.ctaConsole": "打开在线控制台",
  "hero.ctaInstall": "下载各端正式版",

  "metric.hook": "Hook 冷启动",
  "metric.mitosis": "零停机热更新切换",
  "metric.drops": "丢包请求数",
  "metric.zstd": "Rust zstd -19 发行包",
  "metric.spa": "边缘 Web SPA 体积",
  "metric.unsafe": "纯安全 Rust 内核",

  "sec.platforms": "四端全平台官方分发矩阵",
  "sec.platformsSub": "同一 Animus 密码学身份横跨 Apple Silicon 桌面、原生 Android 手机、Linux/macOS 多合一内核与 Cloudflare 边缘控制面。",
  "sec.platformsLink": "全部 SHA-256 校验发行版",

  "plat.macos.kicker": "macOS Apple Silicon",
  "plat.macos.title": "Route A 守护进程与内嵌 Web 控制台",
  "plat.macos.desc": "纯 Rust **Route A 多合一**（`animus` + `animus-daemon -> animus` + `animus-hook`），经 `SHA256SUMS` 校验安装，由回环 HTTP 直出严格 CSP 统一 Web 控制台并支持 LaunchAgent 热重载。",
  "plat.macos.s1": "双通道物理隔离：`wiki.veritas.animus`（stable）/ `.dev`",
  "plat.macos.s2": "保留 `$HOME/.animus/backups/bin-*` 秒级 N-1 原子回滚，直出本地 Web 控制台 `http://127.0.0.1:17420/`",
  "plat.macos.link": "安装 macOS 正式版",

  "plat.android.kicker": "Android 原生客户端",
  "plat.android.title": "Kotlin + Jetpack Compose 客户端",
  "plat.android.desc": "轻量原生 **Kotlin + Jetpack Compose Material 3** 安卓客户端（API 26–35），共享跨语言黄金契约，支持 `stable`/`dev` 双通道与完整 Animus 多中心场管控。",
  "plat.android.s1": "4 大高信噪比主页：对话 · 多中心场 · 上下文 · 设置",
  "plat.android.s2": "90/10 深浅双主题 + 运行期即时中英切换",
  "plat.android.link": "获取 Android APK",

  "plat.kernel.kicker": "Linux & macOS 内核",
  "plat.kernel.title": "Route A 多合一 Rust 运行时",
  "plat.kernel.desc": "单二进制 **Route A 多合一**（`animus` + `animus-daemon -> animus`）搭配独立零异步 `1.36 ms` `animus-hook`，提供 `zstd -19` 归档与 CycloneDX 1.5 SBOM。",
  "plat.kernel.s1": "`#![forbid(unsafe_code)]` + 内核 `peer_cred()` UDS 鉴权",
  "plat.kernel.s2": "多 ACP 6 大引擎隔离调度与活体有丝分裂监管器",
  "plat.kernel.link": "安装 Linux / CLI 内核",

  "plat.edge.kicker": "全球边缘控制平面",
  "plat.edge.title": "Cloudflare Workers 中继盲控制中心",
  "plat.edge.desc": "基于 WebSocket 休眠与 SQLite Durable Objects 的零端口内网穿透，以 `relayBlind: true` 原样透传 **Animus 主权加密**（`noema-cipher/v1`）密文信封。",
  "plat.edge.s1": "74.94 KiB SPA + Google A2A v1.0.1 + 受控人工 EdDSA 审批",
  "plat.edge.s2": "仓库零个人配置；通过 `deploy-cf.mjs` 一键自托管",
  "plat.edge.link": "打开在线控制台",

  "sec.textbook": "8 章完整计算机系统教科书全书",
  "sec.textbookSub": "《Animus 原理全书》：每章均含形式化定义、定理不变量证明、带实测数值的演算案例与定制双语架构图。",
  "sec.textbookLink": "进入封面总纲与符号表 →",

  "sec.topology": "端到端系统全景拓扑",
  "sec.topologySub": "零公网端口的出站 WSS 边缘中继，串联 macOS、Android、Web SPA 与双通道内网守护进程。",

  "topo.portal.kicker": "官方门户与全书",
  "topo.portal.l1": "Cloudflare 静态资源分发",
  "topo.portal.l2": "官网 · 8 章教科书 · 发行版",
  "topo.clients.kicker": "四端全平台客户端",
  "topo.clients.title": "macOS · Android · Web · A2A",
  "topo.clients.l1": "MyGo Metal + Compose APK",
  "topo.clients.l2": "CF Access 登录 + 30s 票据",
  "topo.clients.l3": "NSRP v1 E2EE · A2A v1.0.1",
  "topo.hub.kicker": "Cloudflare 零信任 + Workers",
  "topo.hub.title": "app.animus.wiki（中继盲中心）",
  "topo.hub.c1.title": "RegistryDO（SQLite 单例）",
  "topo.hub.c1.sub": "Ed25519 密钥 · 名片 · ACL · 票据",
  "topo.hub.c2.title": "HarnessSessionDO（按主机分片）",
  "topo.hub.c2.sub": "WS 休眠保活 · 纪元隔离 · SSE",
  "topo.hub.c3.title": "中继盲 NSRP 路由 + 受控审批",
  "topo.hub.c3.sub": "零解密密钥 · Tier 1/2 生成式界面",
  "topo.dev.kicker": "内网主机 · DEV 通道",
  "topo.dev.title": "animus-daemon-dev（Linux）",
  "topo.dev.l2": "多 ACP 引擎 · Animus 多中心替身",
  "topo.dev.l3": "零公网端口 · 仅出站 WSS",
  "topo.stable.kicker": "内网主机 · STABLE 通道",
  "topo.stable.title": "animus-daemon + MyGo（macOS）",
  "topo.stable.l2": "签名 vX.Y.Z · 活体有丝分裂",
  "topo.stable.l3": "零公网端口 · 仅出站 WSS",

  "sec.highlights": "核心架构支柱",
  "sec.highlightsLink": "查看架构参考规范 →",
  "sec.quickstart": "快速开始",

  "card.acp.title": "Multi-ACP 通用多引擎调度",
  "card.acp.desc":
    "统一 ACP 会话适配层，原生兼容 **Antigravity**（强制 `forbid_custom_agent_flag = true`）、**Claude Code**、**Codex**、**Pi**、**OpenCode** 及自定义提供商，并输出标准化能力描述符。",
  "card.mesh.title": "Animus 多中心场与跨机协同",
  "card.mesh.desc":
    "将单一密码学身份投射至任意并行**主权替身（Loci）**与已配对主机，在 macOS **MyGo**、**Android APK** 或 `app.animus.wiki` 实时执行 `prompt`、`steer`、`interrupt` 与 `fork`。",
  "card.memory.title": "四层认知记忆织物",
  "card.memory.desc":
    "KV-Cache 前缀稳定的 `AiMemoryFrame`（≤ 3072 B 不变量）、`CausalMemoryEdge` 症状→根因→不变量图谱、渐进 `L0/L1/L2` 技能索引以及带免疫保护的指数半衰期衰减。",
  "card.selfpr.title": "自主 Self-PR 与活体有丝分裂",
  "card.selfpr.desc":
    "在隔离 git worktree 自动修复缺陷，通过 4 层机器门禁 + 顶级视觉终审，获批人类 EdDSA 签名后执行实测 `27 ms`、`0` 丢包的活体有丝分裂热更新。",
  "card.genui.title": "分级 GenUI 与匀速流式交互",
  "card.genui.desc":
    "Tier 1 原生 `CardSchema`（7 种强类型原语，零 XSS）、基于 `UiArtifactRef` 的 Tier 2 零源沙箱微应用、智能粘性滚动与 3 层渐进式思考/工具披露。",
  "card.release.title": "供应链安全与双通道物理隔离",
  "card.release.desc":
    "40 位 SHA 锁定工作流、Route A 多合一 + `zstd -19` + CycloneDX 1.5 SBOM、零 unsafe UDS `peer_cred()`，以及贯穿桌面、移动与服务端的 `dev`/`stable` 物理隔离。",

  "qs.macos.title": "macOS 稳定版与 Android APK 校验安装",
  "qs.macos.desc": "在 Apple Silicon macOS 上校验 `SHA256SUMS` 安装 Route A CLI/Daemon（支持原子 `--rollback` 与内嵌 Web 控制台），或在 Android 8.0+ 手机安装官方通用 `Animus.apk`。",
  "qs.cf.title": "Cloudflare 自托管官网与边缘中继",
  "qs.cf.desc": "仓库零个人配置污染。通过 `scripts/deploy-cf.mjs` 在部署时动态绑定你的自定义域名与 Zero Trust 访问参数。",
});
