/**
 * A2A Relay, Security, and Releases (macOS, Android APK, Linux) zh-CN translations.
 */
export const zhA2aSecRel = Object.freeze({
  "a2a.tbBanner.body": "边缘路由与协议形式化证明请参阅：",
  "a2a.tbBanner.l1": "第 4 章（中继盲 NSRP v1）",
  "a2a.tbBanner.l2": "第 7 章（Cloudflare 边缘控制平面）",

  "sec.tbBanner.body": "完整密码学与本地防线证明请参阅：",
  "sec.tbBanner.l1": "第 4 章（NSRP v1 主权加密）",
  "sec.tbBanner.l2": "第 8 章（供应链与零 unsafe 防线）",

  "a2a.h1": "Google A2A `v1.0.1` 与自托管 `app.animus.wiki`",
  "a2a.lead":
    "Animus 在 Rust 协议库与 Cloudflare Workers 中继控制面中完整实现了稳定的 **Google A2A `v1.0.1`** 规范（协议头 `A2A-Version: 1.0`，ProtoJSON ADR-001）。",

  "a2a.h2.wire": "1. A2A `v1.0.1` 协议端点",
  "a2a.tbl1.op": "操作类型",
  "a2a.tbl1.jsonrpc": "JSON-RPC 2.0（`POST /a2a/:id`）",
  "a2a.tbl1.http": "HTTP+JSON+SSE（`/a2a/:id/...`）",
  "a2a.op.discovery": "中继 / Harness 能力发现",
  "a2a.op.send": "发送消息",
  "a2a.op.stream": "流式消息",
  "a2a.op.tasks": "查询 / 列举任务",
  "a2a.op.cancel": "取消任务",
  "a2a.op.subscribe": "重连订阅任务流",
  "a2a.op.card": "获取扩展智能体名片",
  "a2a.callout.title": "严格遵循 v1.0.1 规范（拒绝旧版 v0.3）",
  "a2a.callout.body":
    "全部载荷采用扁平 `Part`（`text` | `raw` | `url` | `data`，无 `kind` 字段）、`SCREAMING_SNAKE_CASE` 枚举（`TASK_STATE_*`、`ROLE_*`）、外层键名区分的 `StreamResponse`（`task` | `message` | `statusUpdate` | `artifactUpdate`，无 `final` 或 `index` 字段），以及附带 `google.rpc.ErrorInfo` 详情的 `application/a2a+json`。",

  "a2a.h2.mesh": "2. 跨主机多智能体协同控制端点",
  "a2a.mesh.p1":
    "在标准 A2A v1.0.1 端点之外，`app.animus.wiki` 还暴露了实时多主机 ACP 发现与会话控制接口，受 Cloudflare Access / 对等 Ed25519 JWT + ACL、纪元隔离、RFC 9457 `application/problem+json` 错误规范与 W3C `traceparent` 链路追踪全面保护：",
  "a2a.tbl2.ep": "接口端点",
  "a2a.tbl2.purpose": "功能说明",
  "a2a.mesh.r1": "列举全部已配对 Mesh 主机、在线状态与已发现的 ACP 智能体",
  "a2a.mesh.r2": "返回指定主机上已发现的全部 ACP 智能体（`MeshAgentDescriptor[]`）",
  "a2a.mesh.r3": "经由 `HarnessSessionDO` 分发 `prompt`、`steer`、`interrupt`、`fork`、`attach` 或 `cancel` 指令",
  "a2a.mesh.r4": "直接引导、中断或分叉处于活跃状态的远端 ACP 智能体会话",
  "a2a.mesh.r5": "仅限人工触发的远端主机配置 / 基因 / 记忆零停机热更新",

  "a2a.h2.nat": "3. 基于 WebSocket 休眠的零端口内网穿透",
  "a2a.nat.p1":
    "位于 NAT 内网的守护进程主动向 `wss://app.animus.wiki/relay/v1/connect` 发起出站 TLS 1.3 WebSocket 连接（绑定 URI：`https://animus.wiki/bindings/relay-ws/v1`）：",
  "a2a.nat.li1":
    "**零空载唤醒成本**：`RegistryDO` 与 `HarnessSessionDO` 注册了 `setWebSocketAutoResponse(\"ping\", \"pong\")`。守护进程每 25 秒发送纯文本 `\"ping\"`，Cloudflare 边缘节点直接回复 `\"pong\"` 而无需唤醒 Durable Object。",
  "a2a.nat.li2":
    "**纪元隔离（Epoch Fencing）**：重连守护进程须完成 Ed25519 质询应答并提交经 RFC 8785 JCS + RFC 7515 JWS 签名的 `AgentCard`；旧连接立即以关闭码 `4001` 驱逐。",
  "a2a.nat.li3":
    "**<1 KB 休眠附件预算**：WebSocket 休眠状态附件严格控制在 1 KB 以内；任务流缓冲（200 帧 / 15 分钟）与待审批记录持久化保存在 SQLite DO 存储中。",

  "a2a.h2.selfhost": "4. 自托管与 Cloudflare Zero Trust 部署",
  "a2a.selfhost.p1":
    "仓库在 `web/docs/` 与 `web/app/` 中仅保留干净、零个人配置的 `wrangler.jsonc` 模板。所有账号 ID、自定义域名与 Access 参数均在部署时经由 `scripts/deploy-cf.mjs` 动态注入受 `.gitignore` 保护的临时 `.wrangler.deploy.jsonc`。",
  "a2a.h3.secrets": "所需 GitHub Actions 密钥与变量",
  "a2a.tbl3.name": "名称",
  "a2a.tbl3.kind": "类型",
  "a2a.tbl3.purpose": "用途说明",
  "a2a.kind.secret": "Secret 密钥",
  "a2a.kind.secretVar": "Secret / 变量",
  "a2a.kind.var": "Var 变量",
  "a2a.sec.r1": "最小权限 API 令牌：Workers Scripts:Edit、Workers Routes:Edit、Zone:Read",
  "a2a.sec.r2": "目标 Cloudflare Account ID",
  "a2a.sec.r3": "用于签发受控审批证明的 Base64 PKCS#8 Ed25519 私钥（`EdDSA`）",
  "a2a.sec.r4": "Zero Trust 团队地址，例如 `https://your-team.cloudflareaccess.com`",
  "a2a.sec.r5": "Cloudflare Access 应用受众标识（AUD）",
  "a2a.sec.r6": "自定义域名（如 `animus.wiki` / `app.animus.wiki`）；可选，默认使用 `*.workers.dev`",
  "a2a.h3.accessModes": "Cloudflare Zero Trust 访问模式",
  "a2a.modes.li1":
    "**模式 A（私有舰队 — 推荐）**：使用 Cloudflare Access 全量保护 `app.animus.wiki/*`。人类用户通过 Passkey / GitHub / OTP 登录，已配对守护进程通过按主机签发的服务令牌（`CF-Access-Client-Id` + `CF-Access-Client-Secret`）接入；未认证流量在边缘即被拦截，绝不触发 Worker。",
  "a2a.modes.li2":
    "**模式 B（联邦 A2A 互通）**：使用 Cloudflare Access 保护 `/api/*` 与前端 SPA，对 `/a2a/*` 与 `/relay/v1/connect` 放行并叠加 Cloudflare WAF 限流，依靠第二层 Ed25519 签名 + `b256` 请求体摘要 + `jti` 防重放提供认证保障。",
  "a2a.h3.pairing": "配对内网中的守护进程",

  "sec.h1": "安全架构与 Varlock 凭据代理模型",
  "sec.lead":
    "Animus 基于严格的**纵深防御与互不信任**安全模型构建：任何单一受攻陷组件——无论是提示词注入、不可信交互组件还是中继边缘令牌——都无法静默外泄凭据或绕过审批执行生产变更。",

  "sec.h2.varlock": "1. Varlock 占位符凭据代理（`@secret:<name>`）",
  "sec.varlock.p1": "智能体子进程与 ACP 会话的环境变量中永远不会出现明文 API Key 或服务令牌：",
  "sec.varlock.li1":
    "**`SCRUB_ENV`**：每个派生的子进程仅继承最小白名单环境变量，自动剥离宿主机的云凭据、SSH 代理与敏感密钥。",
  "sec.varlock.li2":
    "**占位符替换**：出站工具与中继配置仅引用不透明占位符，例如 `@secret:animus_relay_token`。",
  "sec.varlock.li3":
    "**路由作用域注入**：Varlock 代理仅在出站请求严格匹配仓库外 `~/.animus/config.toml` 中显式声明的 `(domain, path_prefix, methods)` 路由策略时，才按需解析注入真实凭据。",
  "sec.varlock.li4":
    "**响应脱敏清洗**：任何被远端回显的密钥片段都会在工具输出返回模型轨迹前自动打码清除。",

  "sec.h2.relay": "2. Cloudflare 中继五层安全防线",
  "sec.relay.li1":
    "**第 1 层 — 边缘零信任 Access JWKS**：Worker 通过 Access JWKS 校验 `Cf-Access-Jwt-Assertion` / `CF_Authorization` 签名（`RS256`/`ES256`/`EdDSA`）及 `iss`、`aud`、`exp`、`nbf`。人类身份（`sub`）与服务令牌（`common_name`）严格隔离——服务令牌永不可批准受控变更。`ANIMUS_DEV_UNSAFE_NO_AUTH` 在生产环境永久失效。",
  "sec.relay.li2":
    "**第 2 层 — 设备 Ed25519 与 30 秒 WS 票据**：守护进程使用域分隔 Ed25519 质询签名与 JWS 签名智能体名片认证；对等 Harness A2A 调用要求携带绑定请求体 SHA-256（`b256`）与一次性 `jti` 防重放的 60 秒 Ed25519 JWT，并叠加默认拒绝 ACL（对等节点永久禁止访问 `ops-control`）。浏览器 WebSocket 凭人类会话换取 30 秒一次性票据，且仅经由 `Sec-WebSocket-Protocol` 传递（绝不出现在 URL 查询参数中）。",
  "sec.relay.li3":
    "**第 3 层 — 密码学受控审批闭环**：批准 `TASK_STATE_INPUT_REQUIRED` 变更需有效人工会话（`stable` 通道要求 15 分钟内新鲜认证），由中继使用 PKCS#8 私钥签发绑定 `{approvalId, taskId, diffSha256, decision, approverSub, nonce}` 的不可伪造证明，并由本地守护进程对照固定中继公钥独立验签。",
  "sec.relay.li4":
    "**第 4 层 — Tier 2 零源隔离 Iframe 沙箱**：HTML 交互微应用仅在 `<iframe sandbox=\"allow-scripts\" referrerpolicy=\"no-referrer\" srcdoc=\"...\">`（严禁 `allow-same-origin`）内渲染，并强制注入 CSP `default-src 'none'; connect-src 'none'; form-action 'none'`；静态卫生扫描拒绝 `100vh`、`h-screen`、`allow-same-origin` 及任何 `http(s)://` 外链。",
  "sec.relay.li5":
    "**第 5 层 — 传输加固、SSRF 阻断与日志脱敏**：强制启用 HSTS、`X-Frame-Options: DENY` 与严格 SPA CSP；出站 Webhook 全面拦截 SSRF（拒绝明文 HTTP、`127.0.0.0/8`、RFC1918 私网、`100.64.0.0/10` CGNAT/Tailscale、`169.254.0.0/16`、`::1`、`fc00::/7`），并在结构化日志中自动脱敏敏感字段。",

  "sec.h2.gates": "3. 公开仓库三道防泄漏门禁与供应链加固",
  "sec.gates.p1":
    "个人配置、执行轨迹与凭据严格留存在 git 工作树之外（`ANIMUS_PROFILE_DIR`），并由 `.gitignore`、`.githooks/pre-commit`、CI 中的 `./scripts/privacy-scan.sh --all` 以及 `./scripts/arch-check.sh` 11 项可执行架构门禁全程强制护航：",
  "sec.gates.li1": "**内存安全（门禁 9）**：所有 Rust 库与二进制入口强制声明 `#![forbid(unsafe_code)]`，零 `unsafe` 代码块与函数。",
  "sec.gates.li2": "**契约一致性（门禁 10）**：每次 PR 自动校验 `contracts/openapi/animus-daemon.openapi.yaml`、全部 `contracts/schemas/*.schema.json` 以及跨语言黄金夹具。",
  "sec.gates.li3":
    "**GitHub Actions 40 位 SHA 锁定（门禁 11）**：`.github/workflows/*.yml` 中每条外部 `uses:` 均锁定至 40 位十六进制提交 SHA 以杜绝可变标签劫持；每次版本发布均附带受 `SHA256SUMS` 覆盖的 CycloneDX JSON SBOM。",

  "rel.h1": "版本发布、多端安装与原子回滚",
  "rel.lead":
    "所有官方 `stable` 二进制、macOS Apple Silicon 应用包与通用 Android APK 均严格构建自 `main` 祖先语义化标签（`vX.Y.Z`），随附 `SHA256SUMS` 与 CycloneDX 1.5 SBOM 发布于 GitHub Releases。",
  "rel.ctaBrowse": "浏览 GitHub Releases",
  "rel.ctaLatest": "获取最新稳定版",

  "rel.h2.artifacts": "发行产物清单（macOS · Android · Linux · SBOM）",
  "rel.artifacts.p1":
    "每个正式版本均提供精简 **Route A 多合一**归档包（`animus` + 相对符号链接 `animus-daemon -> animus` + 独立 `1.36 ms` 零异步 `animus-hook`，含 `zstd -19` 与 `.tar.gz` 双格式）、签名版 macOS `Animus.app`、通用 Android `Animus.apk` 以及 CycloneDX 1.5 SBOM——全部受 `SHA256SUMS` 校验覆盖。",
  "rel.tbl.platform": "目标平台",
  "rel.tbl.archives": "发行产物",
  "rel.tbl.contents": "包含内容",
  "rel.plat.macosApp": "macOS Apple Silicon（`darwin/arm64`）",
  "rel.plat.android": "Android 8.0+（`API 26–35`）",
  "rel.plat.macosCli": "macOS Apple Silicon CLI / 守护进程",
  "rel.plat.linux64": "Linux x86_64",
  "rel.plat.linuxArm": "Linux aarch64",
  "rel.plat.sbom": "SBOM 与校验清单",
  "rel.cnt.macosApp": "MyGo 原生 Metal GPU `Animus.app`（`wiki.veritas.animus`，通过 `codesign --verify --deep --strict` 严格验签）",
  "rel.cnt.android": "原生 Kotlin + Jetpack Compose Material 3 客户端（`wiki.veritas.animus`，支持 `stable`/`dev` 双通道）",
  "rel.cnt.cli": "Route A `animus`、`animus-daemon -> animus` 符号链接及独立 `animus-hook`",
  "rel.cnt.sbom": "CycloneDX 1.5 软件物料清单 + 覆盖所有发行产物的 SHA-256 摘要",

  "rel.h2.macos": "macOS Apple Silicon — 一键安装与原子回滚",
  "rel.macos.p1":
    "`scripts/install-stable-macos.sh` 严格限定仅操作 `stable` 通道（`/Applications/Animus.app` 与 `$HOME/.animus/`）：本地存在 `zstd` 时优先下载 `.tar.zst`（否则无缝回退 `.tar.gz`），依次校验 `SHA256SUMS` 与 `codesign --verify --deep --strict`，原生支持 Route A 多合一符号链接（`animus-daemon -> animus`），自动备份 `config.toml` 与旧版二进制至 `$HOME/.animus/backups/`，并保留 `/Applications/Animus.prev.app` 实现秒级原子回滚，全程零干扰 `Animus Dev.app`。",

  "rel.h2.android": "Android（`API 26–35`）— 校验安装通用 APK",
  "rel.android.p1":
    "官方原生安卓客户端（`Animus.apk`，包名 `wiki.veritas.animus`）原生支持 Android 8.0 至 Android 15，仅申请 `INTERNET` 与 `ACCESS_NETWORK_STATE` 最小权限；并排安装的 `dev` 通道使用 `wiki.veritas.animus.dev`（`Animus Dev`），确保开发与生产数据物理零冲突。",

  "rel.h2.linux": "Linux（`x86_64` / `aarch64`）— 校验安装与快速回滚",
});
