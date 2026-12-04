/**
 * Textbook Chapter 6 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh06 = Object.freeze({
  "tb.ch06.kicker": "第 06 章 · 第二篇：自主进化与可强制架构",
  "tb.ch06.lead":
    "阐释 Animus 如何将运行期缺陷转化为机器自验证的隔离补丁，而不腐蚀架构纪律、不泄露隐私、不降低视觉品味——通过四层自动化门禁、永久顶级视觉门禁与回滚率看门狗形成安全闭环。",
  "tb.ch06.m1": "4 层机器验证门禁",
  "tb.ch06.m2": "11 项架构门禁",
  "tb.ch06.m3": "永久顶级视觉门禁",

  "tb.ch06.h2.gravity": "6.1 演进重力下沉定律与 Self-Critique 缺陷扫描",
  "tb.ch06.grav.p1":
    "朴素的“自进化 Agent”习惯把每次报错都塞进系统提示词，导致提示词迅速膨胀并自相矛盾。Animus 在内容寻址 `c1..c8` 基因库中遵循**演进重力下沉定律**：凡能通过确定性代码解决的故障，一律优先下沉到零 Token 税的 Rust 代码与同步钩子（`C7/C8`），其次才是惰性技能（`C6`）、控制面 MCP（`C5`，≤ 2 工具），最后才动用常驻提示词（`C1..C4`，≤ 3072 B）。",
  "tb.ch06.grav.p2":
    "`SelfImproveOrchestrator`（`crates/animus-core/src/self_improve.rs`）持续扫描轨迹日志、回滚遥测与架构门禁诊断；发现复发缺陷后严格在隔离 git worktree 分支（`evolve/auto-<run-id>`）中实施最小化修补，绝不污染线上工作树。",
  "tb.ch06.fig1": "图 6.1 — 六阶段自主自进化闭环：从缺陷扫描、隔离 Worktree、四层机器门禁、永久视觉门禁到人工签名审批与回滚率看门狗。",
  "tb.ch06.svg.k1": "阶段 1 · 缺陷扫描",
  "tb.ch06.svg.k2": "阶段 2 · 隔离修补",
  "tb.ch06.svg.k3": "阶段 3 · 四层门禁",
  "tb.ch06.svg.s1": "Self-Critique 缺陷扫描",
  "tb.ch06.svg.s2": "隔离 evolve/auto-* Worktree",
  "tb.ch06.svg.s3": "隐私 + 11 架构 + 单测 + 回放",
  "tb.ch06.svg.s4k": "阶段 4 · 永久视觉门禁",
  "tb.ch06.svg.s4t": "Carbon High / Neon XHigh",
  "tb.ch06.svg.s4s": "fail-closed 禁 HY 与快模型",
  "tb.ch06.svg.s5k": "阶段 5 · 受控人工审批",
  "tb.ch06.svg.s5t": "人类 EdDSA 签名证明",
  "tb.ch06.svg.s6k": "阶段 6 · 看门狗守护",
  "tb.ch06.svg.s6t": "热更新 + 自动回滚",
  "tb.ch06.svg.law": "演进重力下沉定律：C7/C8 确定性代码与钩子（0 税）> C6 惰性技能 > C5 控制 MCP（≤2）> C1..C4 提示词（≤3KB）",

  "tb.ch06.h2.gates": "6.2 四层自动化验证门禁",
  "tb.ch06.g4.p1": "每笔自主演进补丁（`SelfPrRun`）在进入人工审查前必须顺序通过四层正交机器校验：",
  "tb.ch06.g4.li1": "**第 1 层 — 隐私与脱敏扫描（`./scripts/privacy-scan.sh --all`）**：杜绝任何 API 密钥、私钥头、Tailscale CGNAT IP、本机绝对路径或个人配置落入仓库。",
  "tb.ch06.g4.li2":
    "**第 2 层 — 11 项可强制架构门禁（`./scripts/arch-check.sh`）**：机检 Rust Crate DAG 与 `animus-hook` 零异步红线、Workspace 依赖集中治理、零 `.unwrap()`/`--agent`、Desktop 零 CGO 与纯视图规范、Web 零 `allow-same-origin` 与零 inline `style=`、跨语言黄金契约、版本单一事实源、≤ 750 LOC 反上帝文件上限、`#![forbid(unsafe_code)]`、OpenAPI/JSON Schema 校验与 GitHub Actions 40 位 SHA 锁定。",
  "tb.ch06.g4.li3": "**第 3 层 — 单元测试与跨语言契约测试**：跑通 Rust、Go、Kotlin 与 TypeScript 测试套件，验证全部黄金夹具跨语言字节一致。",
  "tb.ch06.g4.li4": "**第 4 层 — 隔离影子回放（Shadow Replay）**：在隔离 worktree 中重放历史故障轨迹，要求达成 `AttributionVerdict == attributed` 方证明改进源于因果而非偶然。",

  "tb.ch06.h2.visual": "6.3 永久顶级审美视觉门禁（Rust 编译期 Fail-Closed）",
  "tb.ch06.vis.p1":
    "单元测试永远查不出深色模式对比度失效、移动端顶栏重叠、SVG 文字裁切或语言切换闪烁。凡 diff 触及 `web/`、`desktop/`、`genui` 或 `generative_ui`，`crates/animus-core/src/self_improve/ui_visual_gate.rs` 即自动激活**永久 Fail-Closed 视觉门禁**：",
  "tb.ch06.def1.lbl": "定义 6.1",
  "tb.ch06.def1.title": "顶级审美视觉审查策略（v2 Fail-Closed）",
  "tb.ch06.def1.p1": "独立只读视觉审查记录通过 `validate_ui_visual_audit_v2` 当且仅当同时满足：",
  "tb.ch06.def1.li1":
    "**强制顶级视觉审查模型**：仅白名单放行 `Gemini 4 Carbon (high)` 或 `Gemini 4 Neon (xhigh)`（可选叠加 `Claude Opus 5.5 (medium)` 交叉签核，严禁 `high`）；`Gemini 4 Hydrogen (HY)`、`flash`、`lite`、`mini`、`haiku` 等低档快模型在 Rust 代码中**永久封禁并 Fail-Closed 拒收**。",
  "tb.ch06.def1.li2":
    "**完整矩阵与压力覆盖**：逐张串行审阅真实渲染 PNG，完整覆盖 `1440×900`、`1024×768`、`390×844` × `dark`/`light` × `zh-CN`/`en`，且 `break_ui_checked == true`、`bundle_budget_passed == true`。",
  "tb.ch06.def1.li3": "**零缺陷退出与熔断**：严格满足 `P0 == 0`、`P1 == 0`、`interactive_checks_passed == true`，且受 3 轮熔断上限约束（`MAX_UI_VISUAL_AUDIT_ROUNDS = 3`）。",

  "tb.ch06.h2.watchdog": "6.4 受控人工签名审批与热更新后回滚率看门狗",
  "tb.ch06.wd.p1":
    "通过全部机器门禁仅解锁——而非绕过——人类最终主权。补丁进入 `guarded` 审批车道，附带 `diffSha256` 与 `Kill Date`，仅允许新鲜人工会话（绝非 Service Token）签发 Hub EdDSA 证明；热更新生效后由**回滚率看门狗（Revert-Rate Watchdog）**持续监控线损：",
  "tb.ch06.f1.lbl": "公式 6.1 — 热更新后回滚率看门狗与到期自动剪枝谓词",
  "tb.ch06.thm1.lbl": "定理 6.1 · 有界爆炸半径",
  "tb.ch06.thm1.title": "自主演进回归的自限幅自动恢复机制",
  "tb.ch06.thm1.p1":
    "**不变量**：任何导致热更新后回滚率超过 `baseline + threshold` 的自主补丁均无法在生产驻留，且任何未转正的实验性基因均无法在 `Kill Date` 后继续存活。",
  "tb.ch06.thm1.p2":
    "**机制**：一旦 `evaluate_watchdog()` 监测到 `revert_rate_after > revert_rate_before + threshold`，编排器原子将运行态切至 `SelfPrStage::AutoReverted`（`0600` 持久化），瞬时恢复上一版 CAS 基因包，并写入负向因果记忆边防止重蹈覆辙。∎",

  "tb.ch06.ex1.lbl": "演算案例 6.1",
  "tb.ch06.ex1.title": "视觉门禁 Fail-Closed 拒收与回滚率看门狗实算",
  "tb.ch06.ex1.li1":
    "**视觉门禁拦截**：某自主 UI PR 提交了由 `gemini-4-hydrogen-medium` 签名的审查证据。`validate_ui_visual_audit_v2` 命中禁用子串 `hydrogen`，在创建人工审批挑战前即直接转入 `SelfPrStage::Rejected`。",
  "tb.ch06.ex1.li2":
    "**看门狗自动回滚**：设基线 `revert_rate_before = 0.04`（4.0%）、阈值 `threshold = 0.05`（5.0%）。新基因热更新后遥测升至 `revert_rate_after = 0.11`（11.0% > 9.0%），看门狗在 10 ms 内自动切换至 `AutoReverted` 并恢复上一已验证 CAS 摘要。",
  "codebar.tbCh06Gates": "bash（本地执行脱敏扫描与全部 11 项可强制架构门禁）",

  "tb.ch06.tk1": "**演进重力下沉定律**优先将修复沉淀为零 Token 税的 Rust 代码与同步钩子（`C7/C8`），避免提示词腐化。",
  "tb.ch06.tk2": "四层机器门禁 + Rust 固化 Fail-Closed 顶级视觉门禁（`Carbon High`/`Neon XHigh`，禁用 `HY`）防止自主迭代拉低品质。",
  "tb.ch06.tk3": "受控 Diff 人类密码学签名、`Kill Date` 与回滚率自动看门狗将每次自演进的爆炸半径严格封口。",
});
