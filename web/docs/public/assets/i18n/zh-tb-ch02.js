/**
 * Textbook Chapter 2 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh02 = Object.freeze({
  "tb.ch02.kicker": "第 02 章 · 第一篇：执行引擎架构",
  "tb.ch02.lead":
    "深入剖析 Animus 如何通过将零异步数据面与常驻 Rust 控制面物理切断，实测达成 **1.36 ms** 钩子冷启动；同时以编译期+运行期双不变量护栏统一调度六大 ACP 智能体引擎。",
  "tb.ch02.m1": "1.36 ms 实测钩子",
  "tb.ch02.m2": "6 大 ACP 提供商",
  "tb.ch02.m3": "双平面 MCP（零 Token 税）",

  "tb.ch02.h2.dualplane": "2.1 为何同步钩子绝不可拉起异步运行时",
  "tb.ch02.dp.p1":
    "IDE 或编码智能体的每次工具调用、文件落盘与回合收尾都会触发同步生命周期钩子（`SessionStart`、`PreInvocation`、`PreToolUse`、`PostToolUse`、`Stop`、`SessionEnd`）。若钩子进程链接了异步调度器（`tokio`）、HTTP 协议栈（`hyper`/`axum`）、TLS（`rustls`/`openssl`）或脚本虚拟机，单次触发即耗费 40–300 ms，在一轮 60 次工具调用的回合中将凭空吞噬数秒交互延迟。",
  "tb.ch02.def1.lbl": "定义 2.1",
  "tb.ch02.def1.title": "双平面物理分离不变量",
  "tb.ch02.def1.p1":
    "Animus 在 CI 架构门禁 1（`scripts/arch-check.sh`）强制将执行层切分为两个完全隔离的 Crate：（1）**数据面钩子（`animus-hook`）**：纯同步 Rust 二进制，仅依赖 `animus-protocol` 与标准库 Unix 套接字（**零异步、零 TLS、零加密库**）；（2）**常驻控制面（`animus-daemon`）**：集中托管长生命周期 Tokio 任务、ACP 预热子进程池、记忆图谱与 Cloudflare 中继连接。",
  "tb.ch02.fig1": "图 2.1 — 双平面隔离架构：1.36 ms 零异步钩子、常驻控制守护进程与六大 ACP 提供商矩阵。",
  "tb.ch02.svg.c1k": "数据面 · 1.36 ms",
  "tb.ch02.svg.c1sub": "零异步纯同步 Rust 二进制",
  "tb.ch02.svg.c1b1t": "6 大生命周期钩子",
  "tb.ch02.svg.c1b2t": "编译级依赖红线",
  "tb.ch02.svg.c1b2a": "0 tokio / 0 axum / 0 TLS",
  "tb.ch02.svg.c1b2b": "Fail-Safe 0600 UDS 通信",
  "tb.ch02.svg.c2k": "控制面 · 常驻守护",
  "tb.ch02.svg.c2b1t": "控制面 MCP（HTTP）",
  "tb.ch02.svg.c2b1s": "≤ 2 工具 · < 900 Schema Token",
  "tb.ch02.svg.c2b2t": "数据面 MCP（animus-mcp.sock）",
  "tb.ch02.svg.c2b2s": "0 API Token 税 · 任意外部服务",
  "tb.ch02.svg.c2b3t": "实时审批桥接与自主 Goal 循环",
  "tb.ch02.svg.c2b3s": "动态权限拦截 + 多轮 DAG 驱动",
  "tb.ch02.svg.c3k": "通用多 ACP 注册表",
  "tb.ch02.svg.c3t": "6 类隔离智能体引擎",
  "tb.ch02.svg.guardT": "配额陷阱双层不变量",
  "tb.ch02.svg.guardS": "编译门禁 3 + 运行期硬拒",

  "tb.ch02.h2.acp": "2.2 通用多 ACP 提供商注册表与按会话进程隔离",
  "tb.ch02.acp.p1":
    "Animus 不锁定单一厂商 CLI，`crates/animus-acp` 通过统一的 `AcpProviderDescriptor` 与能力位表（`streaming`、`mcpHttp`、`jsonSchemaOutput`、`interactiveSteer`、`forkSession`）抽象全部自主编码引擎：",
  "tb.ch02.tbl.prov": "提供商标识",
  "tb.ch02.tbl.iso": "隔离与传输方式",
  "tb.ch02.tbl.caps": "标准化能力与安全护栏",
  "tb.ch02.p.agy": "预热会话池，隔离 `--gemini-dir` 与 `--app-data-dir`，强制 `forbid_custom_agent_flag = true`。",
  "tb.ch02.p.cc": "流式增量输出、实时引导（Steer）及 Varlock `SCRUB_ENV` 环境变量清洗。",
  "tb.ch02.p.codex": "结构化 JSON Schema 输出、沙箱命令执行与独立 worktree 作用域。",
  "tb.ch02.p.pi": "轻量多模型会话适配器，接入统一回合计量与上下文滚动协议。",
  "tb.ch02.p.custom": "在仓库外 `config.toml` 中以声明式清单注册任意自定义 ACP 可执行程序。",

  "tb.ch02.h2.quota": "2.3 配额陷阱编译期 + 运行期双不变量",
  "tb.ch02.qt.p1":
    "在 Antigravity ACP 中传入自定义 `--agent` 参数会将请求静默路由至不兼容配额池并破坏工作区工具权限。仅靠文档提醒或人工记忆终会在自主重构中失效，因此 Animus 实施**静态 + 动态双层闭环拦截**：",
  "tb.ch02.thm1.lbl": "定理 2.1 · 双层不变量",
  "tb.ch02.thm1.title": "Antigravity 配额陷阱零逃逸证明",
  "tb.ch02.thm1.p1": "**不变量**：Animus 的任何生产构建或运行期配置都绝无可能携带自定义 `--agent` 参数启动 `agy`。",
  "tb.ch02.thm1.p2":
    "**强制证明**：（1）*编译与 CI 静态门禁*：架构门禁 3 扫描 `crates/*/src/**/*.rs` 全部非测试生产代码，凡在 7 个拒收校验白名单文件之外通过 `.arg`/`.args`/`.push`/`vec!` 拼接 `--agent` 一律阻断构建。（2）*运行期 Fail-Closed 防线*：`AcpLaunchConfig::validate()` 在 `Command::spawn` 前审查全部用户动态参数，只要 `provider == Antigravity` 且存在 `--agent` 前缀即返回 `Err(AcpError::ForbiddenCustomAgentFlag)`。静态与动态注入路径均被彻底封闭。∎",

  "tb.ch02.h2.mcp": "2.4 双平面 MCP：消除工具 Schema Token 税",
  "tb.ch02.mcp.p1":
    "将 40 个外部 MCP 工具直接注册进大模型函数调用 Schema，每轮都会白白消耗 12,000–25,000 输入 Token 并拉低工具选择精度。Animus 将 MCP 拆分为极简控制面与无限扩展的数据面：",
  "tb.ch02.f1.lbl": "公式 2.1 — 控制面 MCP Schema Token 硬预算",

  "tb.ch02.h2.goal": "2.5 实时权限审批桥接与自主多轮 Goal 执行循环",
  "tb.ch02.goal.p1":
    "当 ACP 引擎请求高危操作（Shell 写入、破坏性 git 命令或生产热更新）时，`animus-daemon` 将当前 JSON-RPC 回合精确挂起在 `TASK_STATE_INPUT_REQUIRED`，并把强类型 `GuardedApprovalChallenge` 同步推送至 macOS MyGo、Android Compose 与 `app.animus.wiki`。只有当本地验签通过绑定 `diffSha256` 与一次性 `nonce` 的人类 EdDSA 签名证明后，执行才会恢复。",
  "tb.ch02.goal.p2":
    "面向长周期自主目标，**多轮 Goal 执行循环**结合异构 DAG 调度器（确定性 `CodeNode` + 推理型 `AgentNode`）与 3 轮返工熔断器：同一任务单元若连续三次未通过验收，循环立即熔断并向认知记忆（第 3 章）写入结构化 `LearningEdge` 经验边，避免无界消耗 Token。",

  "tb.ch02.ex1.lbl": "演算案例 2.1",
  "tb.ch02.ex1.title": "50 步自主重构回合的延迟与 Token 实测核算",
  "tb.ch02.ex1.p1": "对比常规 Node/Tokio 钩子 + 扁平 35 工具 MCP 方案与 Animus 双平面方案在 50 步重构中的真实开销：",
  "tb.ch02.ex1.li1":
    "**钩子累计延迟**：常规 85 ms/次 × 100 次前后置钩子 = 浪费 **8,500 ms**；Animus `animus-hook` 实测 `1.36 ms` × 100 = 仅 **136 ms**（提速 62.5 倍），且同步通过 `0600` UDS 透传 `X-Animus-Noema-Locus`。",
  "tb.ch02.ex1.li2":
    "**工具 Schema Token 税**：扁平 35 个 MCP 工具（约 14,000 tokens/轮）× 15 轮 = **210,000** tokens；Animus 控制面（2 工具约 620 tokens）+ `animus mcp` CLI 数据面（0 Schema tokens）= 仅 **9,300** tokens（立省 95.6%）。",
  "codebar.tbCh02Cli": "bash（检验零异步钩子依赖树并经数据面 UDS 调用外部 MCP）",

  "tb.ch02.tk1": "将纯同步 `animus-hook`（`1.36 ms`）与常驻 `animus-daemon` 解耦，彻底消除了密集工具循环中的钩子延迟累积。",
  "tb.ch02.tk2": "通用多 ACP 适配配合 `--process-per-session` 与编译+运行期双配额护栏，令六大智能体引擎安全可热插拔。",
  "tb.ch02.tk3": "双平面 MCP 将 API Schema 锁定在 `900 tokens` 以内（≤ 2 工具），同时经 `0600` UDS 无限扩展长尾工具。",
});
