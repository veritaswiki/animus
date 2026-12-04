/**
 * Homepage hero, specs, topology SVG, highlights, and quickstart zh-CN translations.
 */
export const zhHome = Object.freeze({
  "hero.kicker": "开源项目 · MIT OR Apache-2.0 · v0.3.0 · Project NOEMA 与 A2A v1.0.1",
  "hero.h1": "自演进生成式界面与跨主机多智能体协作运行时",
  "hero.lead":
    "Animus 将内存安全（`#![forbid(unsafe_code)]`）的 **Rust** 控制守护进程、**Multi-ACP** 多提供商统一调度（Antigravity、Claude Code、Codex、Pi、OpenCode）、**AI 原生四层认知记忆架构**、带零停机热更新的自主**四层门禁 Self-PR**、零 CGO 的 **MyGo** 原生 GPU 桌面壳，以及零公网端口的 **Cloudflare Workers + Durable Objects** 移动与桌面协同控制面融为一体。",
  "hero.ctaInstall": "安装最新稳定版",
  "hero.ctaNoema": "了解 Project NOEMA",
  "hero.ctaArch": "探索系统架构",
  "hero.ctaConsole": "打开控制台",

  "hero.spec.acp": "Multi-ACP · 6 大提供商",
  "hero.spec.a2a": "A2A 协议 v1.0（规范 v1.0.1）",
  "hero.spec.dev": "dev 通道 · ~/.animus-dev · :17421",
  "hero.spec.stable": "stable 通道 · ~/.animus · :17420",
  "hero.spec.routeA": "Route A 多合一程序 + zstd -19",
  "hero.spec.sha": "40 位 SHA 供应链锁定",

  "topo.portal.kicker": "公开文档门户",
  "topo.portal.l1": "Cloudflare 静态资源分发",
  "topo.portal.l2": "文档 · 版本发布 · 零鉴权",
  "topo.clients.kicker": "客户端与对等节点",
  "topo.clients.title": "手机 / 桌面端 / MyGo",
  "topo.clients.l1": "CF Access 登录 + 30s WS 票据",
  "topo.clients.l2": "标准 A2A v1.0 客户端",
  "topo.clients.l3": "JSON-RPC 与 HTTP+JSON+SSE",
  "topo.hub.kicker": "Cloudflare 零信任 + Workers",
  "topo.hub.title": "app.animus.wiki（A2A v1.0.1 中继）",
  "topo.hub.c1.title": "RegistryDO（SQLite 单例）",
  "topo.hub.c1.sub": "Ed25519 密钥 · 名片 · ACL · 票据 · 审计",
  "topo.hub.c2.title": "HarnessSessionDO（按主机分片）",
  "topo.hub.c2.sub": "WS 休眠保活 · 纪元隔离 · SSE 桥接",
  "topo.hub.c3.title": "移动与桌面 SPA + 受控人工审批",
  "topo.hub.c3.sub": "Tier 1 原生卡片 · Tier 2 零源隔离沙箱",
  "topo.dev.kicker": "内网主机 · DEV 通道",
  "topo.dev.title": "animus-daemon-dev（Linux）",
  "topo.dev.l2": "ACP 按会话进程隔离 · Harness²",
  "topo.dev.l3": "零公网端口 · 仅出站 WSS",
  "topo.stable.kicker": "内网主机 · STABLE 通道",
  "topo.stable.title": "animus-daemon + MyGo（macOS）",
  "topo.stable.l2": "签名 vX.Y.Z 标签 · 原子回滚",
  "topo.stable.l3": "零公网端口 · 仅出站 WSS",

  "sec.topology": "端到端多主机协作拓扑",
  "sec.highlights": "核心架构能力",
  "sec.quickstart": "快速开始",

  "card.acp.title": "Multi-ACP 统一运行时引擎",
  "card.acp.desc":
    "统一的 ACP 会话适配层，原生支持 **Antigravity**（严格遵守 `forbid_custom_agent_flag = true`）、**Claude Code**、**Codex**、**Pi**、**OpenCode** 及自定义提供商，并输出标准化能力描述符。",
  "card.mesh.title": "跨主机多智能体协作网络",
  "card.mesh.desc":
    "通过 **MyGo** 桌面壳或移动端（390px）`app.animus.wiki` 经由 `/api/hosts/:hostId/agents` 与 `/api/mesh/dispatch` 统一调度全部主机与智能体，基于出站休眠 WebSocket 实时执行 `prompt`、`steer`、`interrupt` 与 `fork` 指令。",
  "card.memory.title": "四层认知记忆架构",
  "card.memory.desc":
    "具备 KV 缓存前缀稳定性的 `AiMemoryFrame`（≤ 3072B 前缀不变量）、`CausalMemoryEdge` 症状→根因→不变量因果记忆图、渐进式 `L0/L1/L2` 技能索引，以及带跨机提升机制的效用半衰期衰减。",
  "card.selfpr.title": "自主 Self-PR 与零停机热更新",
  "card.selfpr.desc":
    "自动诊断缺陷并在隔离 git worktree 中修复，依次通过 4 层校验门禁（`privacy_scan`、`arch_check`、`unit_and_contract_tests`、`shadow_replay`），经携带 `diffSha256` 与 `Kill Date` 的受控人工审批后原子应用零停机 `/api/v1/hot-reload`。",
  "card.genui.title": "分级生成式界面与上下文工程",
  "card.genui.desc":
    "Tier 1 原生声明式 `CardSchema`（7 种强类型组件，零 XSS）、基于 `UiArtifactRef` 的 Tier 2 零源隔离沙箱交互视图，以及 FreeHand `working_context.md` 与 `context_rollover` 长周期上下文可靠性保障。",
  "card.release.title": "多合一分发、zstd 与双通道隔离",
  "card.release.desc":
    "精简 Route A 多合一 `animus`（`animus-daemon -> animus` 符号链接）与独立 `<2ms` `animus-hook`，提供 `zstd -19` 与 `tar.gz` 发行包及 CycloneDX SBOM，并强制执行 `dev` 与 `stable` 物理隔离。",

  "qs.macos.title": "macOS 稳定版一键安装（Apple Silicon）",
  "qs.macos.desc":
    "下载经官方校验的 GitHub Release 归档包，核验 `SHA256SUMS`，保留上一版本 `Animus.prev.app`，支持单命令原子回滚。",
  "qs.cf.title": "Cloudflare 自托管文档与中继服务",
  "qs.cf.desc":
    "仓库零个人配置污染。通过 `scripts/deploy-cf.mjs` 在部署时动态绑定你的自定义域名与 Zero Trust 访问参数。",
});
