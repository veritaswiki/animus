/**
 * Textbook Chapter 3 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh03 = Object.freeze({
  "tb.ch03.kicker": "第 03 章 · 第一篇：认知记忆系统",
  "tb.ch03.lead":
    "严格证明朴素向量 RAG 在提示词前部注入动态片段为何会彻底摧毁大模型 KV-Cache 命中率——以及 Animus 如何用 **≤ 3072 B** 前缀稳定注意力工作帧、因果记忆图谱与指数半衰期衰减构建四层认知记忆织物。",
  "tb.ch03.m1": "KV-Cache 前缀证明",
  "tb.ch03.m2": "半衰期衰减公式",
  "tb.ch03.m3": "字节与效用演算",

  "tb.ch03.h2.rag": "3.1 证明：为何朴素向量 RAG 会摧毁大模型 KV-Cache 命中率",
  "tb.ch03.rag.p1":
    "自回归 Transformer 推理按从位置 0 开始的**最长公共 Token 前缀**复用 Key/Value 缓存张量。每当朴素记忆框架把动态 Top-k 向量检索片段、当前时间戳或变化中的回合计数塞入系统提示词前部，位置 p 的 Token 立即与上一轮产生分歧——导致从位置 p 到上下文末尾的 100% KV-Cache 块全盘失效重算。",
  "tb.ch03.thm1.lbl": "定理 3.1 · KV-CACHE 稳定性",
  "tb.ch03.thm1.title": "前缀分区注意力帧的缓存不变性证明",
  "tb.ch03.thm1.p1":
    "**命题**：将工作记忆帧严格划分为有序槽位 `F = [S_stable || S_dynamic]`，其中所有 `stable_prefix == true` 的槽位严格排在 `stable_prefix == false` 之前且总序列化字节满足 `len(F) <= 3072`。只要 `prefix_hash(F_t) == prefix_hash(F_{t+1})`，`S_dynamic` 中的动态更新对整个系统提示词与稳定记忆前缀造成**零** KV-Cache 失效。",
  "tb.ch03.thm1.p2":
    "**证明**：由于 `prefix_hash` 对确定性排序后的 `S_stable` 规范序列化取 SHA-256，两轮哈希相等蕴含 `[0 .. |S_stable|)` 字节级完全一致。由 Transformer 因果注意力下三角掩码性质，位置 `< |S_stable|` 的全部 KV 状态仅依赖其前驱 Token，绝对不受尾部 `S_dynamic` 任何变更影响。∎",
  "tb.ch03.fig1": "图 3.1 — Animus 四层认知记忆织物：前缀稳定注意力帧、带半衰期衰减的因果图谱、L0/L1/L2 渐进技能与联邦归因门控。",
  "tb.ch03.svg.l1k": "第 1 层 · 热工作注意力帧（≤ 3072 B）",
  "tb.ch03.svg.l1s": "稳定前缀（身份 + 不变量）→ SHA-256 prefix_hash [KV-Cache 命中]",
  "tb.ch03.svg.l1d": "动态尾部（当前回合 / 按需召回）",
  "tb.ch03.svg.l2k": "第 2 层 · 因果记忆图谱（CausalMemoryEdge）",
  "tb.ch03.svg.n1": "症状 Symptom",
  "tb.ch03.svg.n2": "根因 RootCause",
  "tb.ch03.svg.n3": "不变量 Invariant",
  "tb.ch03.svg.n4": "验证与爆炸半径",
  "tb.ch03.svg.decK": "指数衰减与免疫保护",
  "tb.ch03.svg.decS": "prevented_failures >= 2 永久免疫",
  "tb.ch03.svg.l3k": "第 3 层 · 渐进式技能索引",
  "tb.ch03.svg.l3s": "L0 摘要索引 → L1 大纲 → L2 完整 URI（惰性按需加载）",
  "tb.ch03.svg.l4k": "第 4 层 · 联邦记忆提升门控",
  "tb.ch03.svg.l4s": "仅 AttributionVerdict == attributed 允许跨机提升",

  "tb.ch03.h2.frame": "3.2 第 1 层：≤ 3072 B 热工作注意力帧与 `prefix_hash` 算法",
  "tb.ch03.l1.p1":
    "第 1 层（`crates/animus-core/src/ai_memory.rs` 中的 `AiMemoryFrame`）同时施加两道硬不变量：`max_bytes = 3072`（3 KiB）防止上下文腐化，以及稳定优先的规范排序，使 SHA-256 `prefix_hash` 跨回合恒定——该摘要同时直接作为第 4 章 NSRP v1 加密的认知上下文 AAD 绑定凭证。",
  "tb.ch03.f1.lbl": "公式 3.1 — 稳定前缀哈希与 3072 B 预算不变量",

  "tb.ch03.h2.causal": "3.3 第 2 层：因果记忆图谱、指数半衰期衰减与免疫保护",
  "tb.ch03.l2.p1":
    "扁平笔记经过数周就会堆积大量互相矛盾的旧经验。第 2 层改用强类型五元**因果记忆边（`CausalMemoryEdge`）**建模：`Symptom → RootCause → Invariant → Verification → BlastRadius`，每条边记录归一化效用分 `u ∈ [0, 1]`、成功阻断故障次数 `prevented_failures` 以及因果归因结论。",
  "tb.ch03.def1.lbl": "定义 3.1",
  "tb.ch03.def1.title": "指数半衰期效用衰减与不变量免疫机制",
  "tb.ch03.def1.p1": "执行 `POST /api/v1/memory/decay`（默认半衰期 `H = 14.0` 天、剪枝阈值 `θ`）时，在确定性时钟 `now` 下逐边判定：",
  "tb.ch03.def1.li1": "**混淆边清除**：凡 `attribution_verdict == Confounded` 的边无条件剪枝清除。",
  "tb.ch03.def1.li2": "**免疫护盾**：凡 `prevented_failures >= 2` 或类型为 `IdentityInvariant` 的边永久免疫衰减剪枝。",
  "tb.ch03.def1.li3": "**指数衰减**：其余边按闲置天数 `t = max(0, (now - last_used_at) / 86400)` 平滑衰减，当且仅当 `u'(t) < θ` 时被安全清理。",
  "tb.ch03.f2.lbl": "公式 3.2 — 指数半衰期效用衰减与免疫判定",

  "tb.ch03.h2.l34": "3.4 第 3 与第 4 层：L0/L1/L2 渐进技能索引与联邦记忆门控",
  "tb.ch03.l34.li1":
    "**第 3 层 — 渐进式技能索引（`SkillIndexEntry`）**：注意力帧仅常驻极简 `L0` 单行触发摘要（每条约 40 字节）；仅当任务命中触发条件时才展开 `L1` 结构大纲，必要时再惰性拉取完整 `L2` 技能 URI，令日常提示词零膨胀。",
  "tb.ch03.l34.li2":
    "**第 4 层 — 联邦记忆提升门控**：在跨主机 Animus Mesh 中，本地经验边绝不盲目广播未证实猜测——必须经影子回放或确定性单测验证达到 `AttributionVerdict == attributed` 方可提升至联邦共享记忆，杜绝错误启发式跨机传染。",

  "tb.ch03.ex1.lbl": "演算案例 3.1",
  "tb.ch03.ex1.title": "闲置 28 天的效用衰减与 3072 B 字节预算实算",
  "tb.ch03.ex1.p1": "设三条初始效用 `u_0 = 0.80` 的因果边在半衰期 `H = 14` 天、剪枝阈值 `θ = 0.25` 下静置 `t = 28` 天：",
  "tb.ch03.ex1.li1": "**边 A（陈旧启发式，`prevented_failures = 0`）**：`u'(28) = 0.80 × 0.5^(28/14) = 0.80 × 0.25 = 0.20 < 0.25` → 自动**剪枝清理**。",
  "tb.ch03.ex1.li2": "**边 B（经验证回归护栏，`prevented_failures = 2`）**：命中 `is_protected_invariant == true` → **永久免疫保留**在 `0.80`。",
  "tb.ch03.ex1.li3": "**边 C（`AttributionVerdict::Confounded`）**：即便 `u_0 = 0.95` 也立即清除，防止伪相关性污染联邦对等节点。",
  "tb.ch03.ex1.li4":
    "**注意力帧预算核算**：`S_stable` 占用 `1,940 B`（身份 + 6 条置顶不变量 + L0 索引），为 `S_dynamic` 留出 `1,132 B`（总计 ≤ `3,072 B`）。连续 20 轮仅刷新 `S_dynamic` 时 `prefix_hash` 始终锁定为 `7d4a...c19e`，提示词 KV-Cache 命中率维持 92% 以上。",
  "codebar.tbCh03Decay": "json（POST /api/v1/memory/decay 演练模式响应）",

  "tb.ch03.h2.tradeoffs": "3.5 设计权衡：四层因果记忆织物 vs 扁平向量 RAG",
  "tb.ch03.to.th1": "维度",
  "tb.ch03.to.th2": "扁平向量 RAG",
  "tb.ch03.to.th3": "Animus 四层认知记忆织物",
  "tb.ch03.to.r1d": "大模型 KV-Cache 命中率",
  "tb.ch03.to.r1a": "Top-k 波动即导致前缀全量失效",
  "tb.ch03.to.r1b": "不可变 `prefix_hash` 分区稳定保命中",
  "tb.ch03.to.r2d": "长期运行记忆膨胀",
  "tb.ch03.to.r2a": "单调堆积、语义噪声递增",
  "tb.ch03.to.r2b": "`≤ 3072 B` 热帧 + 14 天半衰期自动代谢",
  "tb.ch03.to.r3d": "关键安全不变量留存",
  "tb.ch03.to.r3a": "易被低质量相似文本挤出排名",
  "tb.ch03.to.r3b": "`prevented_failures >= 2` 触发永久免疫",
  "tb.ch03.to.r4d": "跨机幻觉传染风险",
  "tb.ch03.to.r4a": "未验证笔记直接全局同步",
  "tb.ch03.to.r4b": "严格受 `AttributionVerdict == attributed` 门控",

  "tb.ch03.tk1": "在 `≤ 3072 B` 注意力帧内强制所有 `stable_prefix` 槽位前置，是从根源守护 Transformer KV-Cache 局部性的关键。",
  "tb.ch03.tk2": "因果记忆边将经验沉淀为可机检的 `Symptom → RootCause → Invariant` 契约，而非模棱两可的对话切片。",
  "tb.ch03.tk3": "14 天指数半衰期衰减实现自动遗忘代谢，而 `prevented_failures >= 2` 确保实战阻断过故障的核心护栏永不遗失。",
});
