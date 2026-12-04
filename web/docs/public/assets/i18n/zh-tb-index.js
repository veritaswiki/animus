/**
 * Textbook Cover, Syllabus, Chapter Titles, Notation Table, and Dependency Graph zh-CN catalog.
 */
export const zhTbIndex = Object.freeze({
  "tb.nav.cover": "总纲与符号表",
  "tb.nav.ch01": "多中心活体运行时",
  "tb.nav.ch02": "多 ACP 与双平面执行",
  "tb.nav.ch03": "四层认知记忆织物",
  "tb.nav.ch04": "主权密码学 NSRP v1",
  "tb.nav.ch05": "并行替身与活体分裂",
  "tb.nav.ch06": "自主进化与架构门禁",
  "tb.nav.ch07": "四端原生与移动工程",
  "tb.nav.ch08": "供应链与生产运维",

  "tb.ch00.title": "Animus 原理全书：多中心活体智能系统",
  "tb.ch00.summary": "完整 8 章目录、形式化符号速查表、章节依赖图谱与分级学习路线。",
  "tb.ch00.tags": "形式化符号 · 章节依赖图 · 学习路线",

  "tb.ch01.title": "多中心活体运行时的第一性原理",
  "tb.ch01.summary": "批判单进程与静态主从 Agent；形式化定义 Animus 多中心场、主权替身、七态流体自动机、单调隔离纪元与脑裂不可能性定理。",
  "tb.ch01.tags": "Animus 多中心场 · 流动主权 · 隔离纪元",

  "tb.ch02.title": "通用多 ACP 引擎与双平面隔离执行",
  "tb.ch02.summary": "解耦 1.36 ms 零异步数据面钩子与常驻控制面；6 大 ACP 注册表、按会话进程隔离、配额陷阱双不变量、实时审批桥接与自主 Goal 循环。",
  "tb.ch02.tags": "1.36ms 钩子 · 多 ACP 引擎 · 双平面 MCP",

  "tb.ch03.title": "AI 原生四层认知记忆织物",
  "tb.ch03.summary": "证明朴素向量 RAG 如何摧毁 KV-Cache；≤3072 B 注意力工作帧与 prefix_hash、因果图谱指数半衰期衰减、免疫保护与 L0/L1/L2 渐进技能。",
  "tb.ch03.tags": "KV-Cache 前缀 · 因果图谱 · 半衰期衰减",

  "tb.ch04.title": "认知端到端主权加密（Animus Sovereign Cipher / NSRP v1）",
  "tb.ch04.summary": "离线递归谱系证书与权限衰减定理、临时 X25519 + 抗量子 KEM 槽位、ChaCha20-Poly1305 双棘轮、认知 AAD 绑定、5 类对抗证明与中继盲路由。",
  "tb.ch04.tags": "离线谱系证书 · 双棘轮 AEAD · 中继盲加密",

  "tb.ch05.title": "无限并行替身与零停机活体有丝分裂热更新",
  "tb.ch05.summary": "动态端口与真实 OS 子进程双基底调度、任意深度升格 Prime、7 阶段零停机接管（实测 27 ms / 0 丢请求）、Fail-Closed 回滚证明与零僵尸回收。",
  "tb.ch05.tags": "27ms 热切换 · 0 丢请求 · Fail-Closed 回滚",

  "tb.ch06.title": "自主自进化闭环与可强制工程架构",
  "tb.ch06.summary": "Self-Critique 到隔离 Worktree 修补、4 层机器验证门禁、永久顶级视觉门禁（Carbon High/Neon XHigh，禁用 HY）、人工签名审批与回滚率看门狗。",
  "tb.ch06.tags": "4 层机器门禁 · 永久视觉门禁 · 回滚看门狗",

  "tb.ch07.title": "跨四端原生与移动工程体系",
  "tb.ch07.summary": "零 CGO MyGo Metal 桌面端、原生 Kotlin + Jetpack Compose 安卓端、74.94 KiB Cloudflare 边缘控制平面、匀速流式、智能粘性滚动与 90/10 零胶囊设计。",
  "tb.ch07.tags": "MyGo Metal · Android Compose · 边缘控制面",

  "tb.ch08.title": "供应链安全、双通道隔离与生产级运维",
  "tb.ch08.summary": "dev/stable 物理隔离矩阵、Route A 多合一 + zstd -19（2.62 MiB）、CycloneDX 1.5 SBOM、40 位 SHA 锁定、零 unsafe UDS peer_cred() 与 N-1 原子回滚。",
  "tb.ch08.tags": "Route A zstd · 0 unsafe · UDS peer_cred()",

  "tb.idx.kicker": "完整计算机系统教科书全书 · 全 8 章 · 2026 版",
  "tb.idx.lead":
    "一部系统阐释自进化多中心自主智能体设计与工程实践的完整教科书——贯通 **1.36 ms** 零异步钩子、**KV-Cache 稳定认知记忆**、**中继盲双棘轮密码学**、**27 ms 活体有丝分裂热更新**与四端原生工程交付。",
  "tb.idx.m1": "8 章完整正文",
  "tb.idx.m2": "9 张定制架构图",
  "tb.idx.m3": "形式化定义、定理证明与演算案例",
  "tb.idx.m4": "中英完整双语",

  "tb.idx.h2.preface": "1. 前言与第一性原理主旨",
  "tb.idx.preface.p1":
    "现代软件工程习惯将 AI 智能体视作附着在脆弱单进程脚本后的无状态聊天外壳。一旦自主系统需要跨天持续运行、横跨笔记本/手机/云服务器、在不中断活跃回合的前提下原地升级二进制、穿越不可信云中继保护隐私思维链，并自我验证补丁而不拉低视觉体验，传统架构便会瞬间瓦解。",
  "tb.idx.preface.p2":
    "本书完整呈现 **Animus** 的理论基石与生产级系统架构。每一章均将形式化定义与数学不变量、真实 Rust/Go/Kotlin/TypeScript 工程机制、带具体字节/哈希/毫秒指标的演算案例以及显式设计权衡融为一体。",

  "tb.idx.h2.deps": "2. 全书八章架构依赖图谱",
  "tb.idx.deps.p1":
    "全书分为递进三篇：**第一篇（第 1–3 章）**奠定运行时身份、隔离执行与认知记忆基石；**第二篇（第 4–6 章）**构建端到端密码学、零停机活体热升级与门禁驱动的自进化闭环；**第三篇（第 7–8 章）**落地四端原生客户端与生产级供应链运维。",
  "tb.idx.fig1": "图 0.1 — 《Animus 原理全书》全 8 章理论依赖有向无环图。",
  "tb.svg.dep.l1": "第一篇 · 运行时与认知记忆基石",
  "tb.svg.dep.c1": "多中心场与隔离纪元",
  "tb.svg.dep.c2": "多 ACP 与双平面执行",
  "tb.svg.dep.c3": "四层认知记忆织物",
  "tb.svg.dep.l2": "第二篇 · 主权密码学、活体分裂与自进化",
  "tb.svg.dep.c4": "主权密码学（NSRP v1）",
  "tb.svg.dep.c5": "并行替身与活体分裂",
  "tb.svg.dep.c6": "自进化闭环与视觉门禁",
  "tb.svg.dep.l3": "第三篇 · 四端原生交付与生产级运维",
  "tb.svg.dep.c7": "四端原生、移动与边缘交互体系",
  "tb.svg.dep.c8": "供应链安全、双通道与生产运维",

  "tb.idx.h2.notation": "3. 形式化符号与核心术语速查表",
  "tb.idx.tbl.sym": "符号 / 协议类型",
  "tb.idx.tbl.ch": "出处",
  "tb.idx.tbl.def": "在 Animus 体系中的形式化含义",
  "tb.idx.n1": "锚定于 Ed25519 根公钥 `pk_root` 的 Animus 多中心场，包含活跃替身集 `L` 与单调隔离纪元 `E`。",
  "tb.idx.n2": "经 Ed25519 签名的主权租约，仅当 `E_new > E_prev` 时合法替代旧主（根除脑裂）。",
  "tb.idx.n3": "热工作注意力帧，划分为不可变稳定前缀（摘要为 `prefix_hash`）与动态尾部。",
  "tb.idx.n4": "指数效用半衰期衰减公式（默认 `H = 14` 天）；当 `prevented_failures >= 2` 时永久免疫。",
  "tb.idx.n5": "离线递归谱系证书，强制能力单调衰减 `caps(child) ⊆ caps(parent)` 与 `revocation_epoch` 断枝吊销。",
  "tb.idx.n6": "Animus 主权加密协议：临时 X25519 + 抗量子 KEM 槽位 + ChaCha20-Poly1305 双棘轮 + 认知 AAD。",
  "tb.idx.n7": "7 阶段生物式活体热更新状态机，在回收与回滚双路径均保障 `dropped_requests == 0`。",
  "tb.idx.n8": "因果归因判定标签（`attributed` | `confounded` | `no_entry`），门控联邦记忆提升与 Self-PR 合入。",
  "tb.idx.n9": "Fail-Closed 视觉审查凭证，强制由 `Gemini 4 Carbon High` / `Neon XHigh` 审至 `P0:0, P1:0`。",
  "tb.idx.n10": "物理通道隔离规范，严格切分 `dev`（`:17421`、`~/.animus-dev`）与 `stable`（`:17420`、`~/.animus`）。",

  "tb.idx.h2.tracks": "4. 推荐分级学习路线",
  "tb.idx.t1.title": "分布式系统与运行时工程师",
  "tb.idx.t1.desc": "深入多中心场身份模型、亚 2ms 钩子、KV-Cache 认知记忆与 27ms 零停机活体有丝分裂。",
  "tb.idx.t2.title": "密码学与安全审计专家",
  "tb.idx.t2.desc": "审阅离线谱系衰减、双棘轮认知 AAD、中继盲零知识路由与零 unsafe 本机防线。",
  "tb.idx.t3.title": "全栈客户端与生产运维架构师",
  "tb.idx.t3.desc": "贯通自进化门禁、macOS Metal、Android Compose、边缘 SPA 与 SBOM 原子回滚。",

  "tb.idx.h2.chapters": "5. 全书八章完整目录",
});
