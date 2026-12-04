/**
 * Architecture and Dual-Channel Isolation documentation pages zh-CN translations.
 */
export const zhArchChannels = Object.freeze({
  "arch.tbBanner.body": "深入形式化推导请阅读《Animus 原理全书》相关章节：",
  "arch.tbBanner.l1": "第 2 章（多 ACP）",
  "arch.tbBanner.l2": "第 3 章（认知记忆）",
  "arch.tbBanner.l3": "第 6 章（自进化）",
  "arch.tbBanner.l4": "第 7 章（四端交互）",

  "channels.tbBanner.body": "完整运维防线证明、零 unsafe UDS `peer_cred()` 鉴权与 N-1 原子回滚机制请参阅：",
  "channels.tbBanner.link": "阅读第 8 章 →",

  "arch.h1": "Animus 系统架构",
  "arch.lead":
    "Animus 将持久执行层、上下文工程、桌面与移动原生 GPU 渲染以及跨主机多智能体联邦清晰解耦为职责分明的独立平面。",

  "arch.h2.harness": "1. Harness² 双速自演进（`c1..c8`）",
  "arch.harness.p1":
    "每套 Harness 配置均在内容寻址基因库（CAS）中按 8 个原子基因分区存储，并严格遵循**演进重力下沉定律**——确定性代码与钩子优先，常驻提示词垫底：",
  "arch.tbl.gene": "基因层",
  "arch.tbl.scope": "适用范围",
  "arch.tbl.priority": "优先级",
  "arch.tbl.budget": "预算与硬不变量",
  "arch.tbl.r1.scope": "确定性 Rust 代码节点与同步生命周期钩子",
  "arch.tbl.r1.prio": "第 1 级（最高）",
  "arch.tbl.r1.budget": "零 LLM Token 税；硬性确定性校验器",
  "arch.tbl.r2.scope": "按需渐进加载的技能包与操作手册",
  "arch.tbl.r2.prio": "第 2 级",
  "arch.tbl.r2.budget": "仅在命中触发条件时惰性加载",
  "arch.tbl.r3.scope": "控制面 MCP 工具暴露面",
  "arch.tbl.r3.prio": "第 3 级",
  "arch.tbl.r3.budget": "硬上限：≤ 2 个工具（< 900 tokens）",
  "arch.tbl.r4.scope": "角色设定、项目规范、输出策略与自动触发索引",
  "arch.tbl.r4.prio": "第 4 级（最低）",
  "arch.tbl.r4.budget": "常驻提示词硬顶 ≤ 3 KB（3072 字节）",
  "arch.harness.li1":
    "**快回路（Fast Loop）**：在 `$ANIMUS_PROFILE_DIR/traces/` 中以零额外采样成本捕获运行轨迹与执行反馈。",
  "arch.harness.li2":
    "**慢回路（Slow Loop）**：按需开启的异步隔离 worktree 影子回放，产出携带 `AttributionVerdict`（`attributed` / `confounded` / `no_entry`）归因结论的 `EvolutionProposal` 补丁；仅因果归因成立的改进才允许写回长期记忆。",
  "arch.harness.li3":
    "**爆炸半径车道与自动剪枝**：演进提案默认进入 `guarded` 受控审批车道并附带 `Kill Date`，当 `revert_rate > 0.15` 时触发自动剪枝；单单元返工票强制执行 3 轮熔断器，并将结构化 `LearningEdge` 经验规则回馈至任务 DAG 拆分器。",

  "arch.h2.freehand": "2. FreeHand 长周期上下文工程",
  "arch.freehand.p1":
    "为防止长会话出现上下文腐化，`animus-core` 将活跃工作状态外置到提示词窗口之外：",
  "arch.freehand.li1": "状态外置于 `.animus/working_context.md` 与只追加（append-only）的 `journal.jsonl` 日志。",
  "arch.freehand.li2":
    "`PreInvocation` 钩子自动注入单行计量尾标 `[animus-meter] turn=N in=... out=... cache_hit=...% ctx=...% rollover=...`。",
  "arch.freehand.li3":
    "当上下文占用接近阈值（兜底 500K tokens）时，模型自动发起干净的 `context_rollover`，并生成结构化交接摘要实现无损接力。",

  "arch.h2.acp": "3. Multi-ACP 统一引擎与双平面 MCP",
  "arch.acp.li1":
    "**Multi-ACP 提供商矩阵**：`animus-acp` 自动发现并托管 `antigravity`、`claude-code`、`codex`、`pi`、`opencode` 及 `custom` 运行时，显式暴露 `AcpProviderCapabilities`（`streaming`、`mcpHttp`、`jsonSchemaOutput`、`interactiveSteer`、`forkSession`）。",
  "arch.acp.li2":
    "**按会话进程隔离**：`animus-acp` 以 `--process-per-session`、独立 `--gemini-dir` 与独立 `--app-data-dir` 启动 `agy`，并通过预热会话池摊薄冷启动耗时；对 Antigravity 严格禁止自定义 `--agent` 参数（`forbid_custom_agent_flag = true`）。",
  "arch.acp.li3":
    "**控制面 MCP（HTTP）**：至多暴露 2 个精炼工具（`animus_render_ui`、`animus_control`），将 API Schema 开销严格压在 900 tokens 以内。",
  "arch.acp.li4":
    "**数据与长尾平面（`animus mcp` CLI）**：经由 `0600` 权限的 Unix 域套接字（`animus-mcp.sock`）接入数十个外部 MCP 服务，对模型 API 产生 **0 工具 Schema Token 占用**。",

  "arch.h2.memory": "4. AI 原生四层认知记忆网络",
  "arch.memory.p1":
    "超越扁平聊天记录，Animus 运行由 `/api/v1/memory/{frame,graph,decay}` 驱动的确定性四层认知记忆引擎：",
  "arch.memory.li1":
    "**注意力工作帧（`AiMemoryFrame`）**：默认硬上限 ≤ 3072 字节；强制执行严格的 KV 缓存前缀顺序（所有 `stablePrefix: true` 的身份与因果不变量槽位必须位于动态槽位之前）。",
  "arch.memory.li2":
    "**因果记忆图（`CausalMemoryEdge`）**：持久化结构化的 `symptom → rootCause → invariant → verification → blastRadius` 因果边，按惊奇度权重、已阻断故障数与因果归因进行动态评分。",
  "arch.memory.li3":
    "**渐进式技能索引（`SkillIndexEntry`）**：采用 L0 摘要 → L1 大纲 → L2 URI 懒加载三级展开机制，使提示词膨胀趋近于零。",
  "arch.memory.li4":
    "**效用半衰期衰减与联邦提升**：以默认 14 天半衰期指数衰减自动清理低于阈值的陈旧边，同时永久保留免疫不变量（`prevented_failures >= 2`），并将高价值记忆边在跨主机 Mesh 中联邦推广。",

  "arch.h2.selfpr": "5. 自主反思、四层门禁 Self-PR 与零停机热更新",
  "arch.selfpr.p1":
    "由 `/api/v1/evolve/self-improve` 与 `/api/v1/hot-reload` 组成的演进管线安全闭合了自改进闭环：",
  "arch.selfpr.li1":
    "**隔离 Worktree 补丁修复**：从执行轨迹、回滚遥测与架构门禁日志中诊断复发缺陷，并严格在独立隔离的 git worktree 分支（`evolve/auto-*`）中生成补丁。",
  "arch.selfpr.li2":
    "**四层强制校验门禁 + 顶级视觉门禁**：每次 `SelfPrRun` 必须依次通过 `privacy_scan`、`arch_check`（11/11 门禁）、`unit_and_contract_tests` 与 `shadow_replay`（且 `attributionVerdict = \"attributed\"`），UI 变更须额外通过 `Gemini 4 Carbon High` / `Neon XHigh` 视觉终审，方可解锁受控人工审批。",
  "arch.selfpr.li3":
    "**零停机热更新**：获批的基因、规则与记忆索引通过 `POST /api/v1/hot-reload`（或 `POST /api/mesh/hosts/:hostId/hot-reload`）原子生效，不中断任何在线 ACP 会话。",

  "arch.h2.genui": "6. 分级生成式界面、MyGo GPU 桌面与原生 Android Compose",
  "arch.genui.p1":
    "由同步 `Stop` 钩子在 `strict_genui` 模式下强制保障（同步提供 `compact` 与 `plain` 模式）：",
  "arch.genui.li1":
    "**Tier 1（约占 80%–85% 回合）**：强类型声明式 `CardSchema` JSON，内置 7 种原生组件原语——`summary`、`kpi_row`、`compare_table`、`diff_approval`、`dag_status`、`code_block` 与 `action_bar`，零任意 HTML、零 XSS 风险。",
  "arch.genui.li2":
    "**Tier 2（约占 15%–20% 回合）**：预置 `ui://` 模板（`ui_template`）与自包含离线 `html_widget` 微应用，仅在不可信零源沙箱中渲染。原始 HTML **永不**落盘写入轨迹——历史记录仅保存 `UiArtifactRef { ui_artifact_id, summary, content_sha256 }`。",
  "arch.genui.li3":
    "**四端原生覆盖**：Apple Silicon 零 CGO **MyGo** Metal GPU `Animus.app`、原生 **Kotlin + Jetpack Compose Material 3** 安卓 `Animus.apk`，以及 `74.94 KiB` Cloudflare 边缘 SPA 共享同一黄金契约 SSOT。",

  "channels.h1": "双通道物理隔离规范（`dev` 与 `stable`）",
  "channels.lead":
    "Animus 在同一台主机与移动设备上对开发验证（`dev`）与日常生产主力（`stable`）强制实施物理边界隔离。启动时由 `ChannelSpec::ensure_isolated` 自动阻断任何跨通道污染。",
  "channels.h2.matrix": "物理边界隔离对照矩阵",
  "channels.tbl.dim": "隔离维度",
  "channels.tbl.devCh": "通道",
  "channels.tbl.stableCh": "通道（默认）",
  "channels.r1": "环境变量",
  "channels.r2": "仓库外配置根目录",
  "channels.r3": "主配置文件",
  "channels.r4": "中继 Ed25519 私钥",
  "channels.r5": "ACP 隔离目录",
  "channels.r6": "守护进程 UDS（`0600`）",
  "channels.r7": "本地 HTTP/2 + SSE 监听地址",
  "channels.r8": "macOS 与 Android 应用标识",
  "channels.r9": "Linux systemd 用户服务",
  "channels.r10": "macOS LaunchAgent 配置",
  "channels.r11": "已安装二进制路径",

  "channels.h2.dev": "远端 Linux `dev` 通道开发工作流",
  "channels.dev.p1":
    "在 Linux 开发主机上统一使用 `scripts/dev-ctyun.sh`。若 `ANIMUS_CHANNEL` 不为 `dev`，或 `ANIMUS_PROFILE_DIR` 指向 `~/.animus` 内部，脚本将直接拒绝执行。",

  "channels.h2.promo": "单向稳定版晋升策略",
  "channels.callout.title": "稳定通道严格红线",
  "channels.callout.body":
    "`stable` 主机**严禁**拉取任意开发分支、worktree 或未经校验的构建产物。版本晋升严格遵循单向流：`feat/*` → Pull Request → CI 与隐私门禁 → `main` → 经校验为 `origin/main` 祖先的语义化标签 `vX.Y.Z` → GitHub Release + `SHA256SUMS` → `stable` 升级。",
  "channels.promo.p1":
    "经由 `app.animus.wiki` 下发的远端 `ops.deploy` 指令会在 Cloudflare Worker 边缘节点与本地守护进程两端双重校验同一条红线。",
});
