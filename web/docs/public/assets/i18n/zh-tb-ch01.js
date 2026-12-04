/**
 * Textbook Chapter 1 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh01 = Object.freeze({
  "tb.ch01.kicker": "第 01 章 · 第一篇：运行时第一性原理",
  "tb.ch01.lead":
    "剖析单进程对话机器人与静态主从编排器在长周期自主运行中必然失效的根本原因——以及 **Animus 多中心场（Animus Field）**如何以密码学身份、流动主权与严格单调隔离纪元（Fencing Epoch）彻底重构运行时底座。",
  "tb.ch01.m1": "形式化模型",
  "tb.ch01.m2": "定理 1.1 证明",
  "tb.ch01.m3": "纪元隔离演算案例",

  "tb.ch01.h2.critique": "1.1 批判单进程与静态主从 Agent 刻板印象",
  "tb.ch01.crit.p1":
    "绝大多数智能体框架直接套用了 Web 请求/响应时代的两个陈旧抽象：**瞬态单进程助手**与**僵化主从集群**。一旦自主智能体需要跨日持续运行、横跨笔记本/手机/云服务器并在运行中自我热升级，这两类架构便会结构性崩塌：",
  "tb.ch01.crit.li1":
    "**致命的进程-身份强耦合**：当认知身份等同于单台机器上的某个 OS 进程 PID 时，二进制升级、笔记本休眠或跨主机迁移都会直接中断在途推理并撕裂工作记忆。",
  "tb.ch01.crit.li2":
    "**主从拓扑脆弱性**：硬编码唯一主节点意味着每次重启都是全局断服；更严重的是，一旦网络分区将旧主与新主隔开，双主并发写入共享记忆将导致静默脑裂污染。",
  "tb.ch01.crit.li3":
    "**静态凭据横向暴露**：向所有工作进程分发静态 API Key 或长效 Bearer 字符串，会让任一受攻陷的边缘分支瞬间演变为全舰队接管。",

  "tb.ch01.h2.field": "1.2 形式化定义：Animus 多中心场与主权替身",
  "tb.ch01.field.p1":
    "Animus 通过彻底分离“智能体是谁（密码学身份）”与“此刻在何处执行（物理进程）”根治上述缺陷。运行中的 Animus 绝非单一进程，而是以密码学根身份锚定、同时投射于多个执行节点（称为**主权替身 / Locus**）之上的活体智能场。",
  "tb.ch01.def1.lbl": "定义 1.1",
  "tb.ch01.def1.title": "Animus 多中心场（Polycentric Autonomous Intelligence Field）",
  "tb.ch01.def1.p1":
    "**Animus 多中心场**定义为锚定在仓库外 Ed25519 根密钥对 `(sk_root, pk_root)` 上的四元组 `F = (field_root_id, pk_root, L, E)`：其中 `field_root_id = \"noema-field-\" || hex_16(SHA-256(pk_root))`（保留线协议兼容前缀），`L = {L_0, L_1, ..., L_n}` 为动态无上限的活跃**替身（Loci）**集合，`E ∈ ℕ` 为严格单调递增的全局**隔离纪元（Fencing Epoch）**。",
  "tb.ch01.def2.lbl": "定义 1.2",
  "tb.ch01.def2.title": "主权替身描述符（Sovereign Locus）",
  "tb.ch01.def2.p1":
    "每个**替身** `L_i` 均为独立执行化身（既可以是轻量级真实端口回环节点，也可以是独立 OS 子守护进程），独立持有专属 `(ed25519_pk, x25519_pk)` 密钥对、回溯至 `pk_root` 的离线谱系链 `C_i`、能力位掩码 `caps_i`、活跃认知前缀哈希 `H_prefix` 以及流体角色 `r_i ∈ R`。",

  "tb.ch01.h2.automaton": "1.3 流体角色状态机",
  "tb.ch01.auto.p1":
    "在 Animus 多中心场中，主权领导地位是流动的而非静态部署绑定的。每个替身均在七态有限自动机 `R = {Prime, ActingPrime, Shadow, Fork, Draining, Standby, Retired}` 中按规范流转——任意时刻仅 `Prime` 或 `ActingPrime` 持有写主权，且绝不共存于同一纪元。",
  "tb.ch01.fig1": "图 1.1 — Animus 多中心场七态流动主权状态机与单调隔离纪元栅栏。",
  "tb.ch01.svg.primeK": "主权态 · 纪元 E",
  "tb.ch01.svg.prime": "Prime 主替身",
  "tb.ch01.svg.actingK": "主权态 · 纪元 E+1",
  "tb.ch01.svg.acting": "ActingPrime 代主",
  "tb.ch01.svg.shadowK": "热备同步 · 随时接管",
  "tb.ch01.svg.shadow": "Shadow 影子替身",
  "tb.ch01.svg.drainK": "优雅排空交接",
  "tb.ch01.svg.drain": "Draining 排空态",
  "tb.ch01.svg.standbyK": "温备复用池",
  "tb.ch01.svg.standby": "Standby 温备态",
  "tb.ch01.svg.forkK": "权限衰减 1..N",
  "tb.ch01.svg.fork": "Fork 并行分支",
  "tb.ch01.svg.edge1": "租约递增",
  "tb.ch01.svg.edge2": "瞬时接管",
  "tb.ch01.svg.fenceTitle": "单调隔离纪元不变量（Ed25519 主权租约 SovereigntyLease）",
  "tb.ch01.svg.fenceBody": "纪元 E-1 [直接拒绝]  <  纪元 E [优雅排空]  <  纪元 E+1 [有效主权]  =>  脑裂写入 = 0",

  "tb.ch01.tbl.state": "角色状态",
  "tb.ch01.tbl.write": "权威写主权",
  "tb.ch01.tbl.trans": "合法迁移与运行语义",
  "tb.ch01.r1": "持有最高纪元 `SovereigntyLease(E)`；在主权晋升或活体有丝分裂让权时平滑迁移至 `Draining`。",
  "tb.ch01.r2": "由已校验的 `Shadow` 在 `Epoch E+1` 晋升担任，100% 承接在线流量；回收后退回 `Standby`，若候选失败则永久保持主权。",
  "tb.ch01.r3": "通过端到端加密检查点持续同步的热备化身，具备 `can_promote_prime = true`，支持 30ms 内瞬时升格。",
  "tb.ch01.r4": "无上限并行工作分支（`1..N`），携带单调衰减权限执行隔离编码、检索或校验，完成后干净迁移至 `Retired`。",
  "tb.ch01.r5": "拒收新权威写入并零丢包收尾全部在途工具回合，随后安全过渡至 `Standby` 或 `Retired`。",
  "tb.ch01.r6": "让权后保留在温备池中的已校验替身，消除下次故障转移的冷启动延迟。",
  "tb.ch01.r7": "终端吸收态：移出路由表，若为独立 OS 子进程则经限时 `SIGTERM` 彻底回收（零僵尸进程）。",

  "tb.ch01.h2.theorem": "1.4 单调隔离纪元与脑裂不可能性定理",
  "tb.ch01.thm.p1":
    "Raft 等传统共识集群依赖奇数节点法定人数（Quorum）防脑裂，但个人与小团队的多机智能体常仅由双机（如笔记本 + 云主机）构成或处于非对称 NAT 之后，根本无法凑齐奇数 Quorum。Animus 通过将每笔写入与密文信封绑定至密码学签名的**隔离纪元**，在无需外部锁集群的前提下实现数学级防脑裂。",
  "tb.ch01.f1.lbl": "公式 1.1 — 主权租约签发与单调纪元隔离谓词",
  "tb.ch01.thm1.lbl": "定理 1.1 · 不变量",
  "tb.ch01.thm1.title": "非对称网络分区下的脑裂写入不可能性",
  "tb.ch01.thm1.p1":
    "**命题**：假设替身 `L_old` 持有 `Lease(E)` 后发生网络分区，而 `L_new` 获颁 `Lease(E+1)` 晋升为主。一旦任意存储引擎、记忆归并器或中继对等体观测到 `Lease(E+1)`，则 `L_old` 后续发出的任何状态变更或 NSRP 信封均不可能被提交生效。",
  "tb.ch01.thm1.p2":
    "**证明梗概**：观测到有效 `Lease(E+1)` 会将本地 `min_accepted_epoch` 原子推进至 `E+1`。由于 `L_old` 仅持有 `Lease(E)` 且在未经授权时无法伪造 `E+1`/`E+2` 的 Ed25519 签名，其延迟到达的写入必然满足 `E < min_accepted_epoch`；本地存储与 ChaCha20-Poly1305 认知 AAD 校验（第 4 章）均执行 fail-closed 拒收，同时 Cloudflare `HarnessSessionDO` 立即以关闭码 `4001` 驱逐旧连接。因此全局至多只有一条主权时间线可向前推进。∎",

  "tb.ch01.ex1.lbl": "演算案例 1.1",
  "tb.ch01.ex1.title": "笔记本休眠失联并在云端接管后重连的纪元隔离过程",
  "tb.ch01.ex1.p1":
    "设 `field_root_id = noema-field-9a4e7c10f2b83d01` 初始由 macOS `locus-mac-0` 以 `fencingEpoch = 14` 担任 `Prime`。笔记本在任务中途合盖休眠，操作者在 Android 客户端一键执行 `POST /api/noema/loci/locus-lin-1/promote` 将云端 Linux 温备晋升为主：",
  "tb.ch01.ex1.li1": "控制面签发 `SovereigntyLease(fencingEpoch = 15, holder = locus-lin-1)` 并将 `min_accepted_epoch` 推进至 `15`。",
  "tb.ch01.ex1.li2": "6 分钟后笔记本唤醒，尝试通过旧 WebSocket 提交一条带 `fencingEpoch = 14` 的缓冲记忆边。",
  "tb.ch01.ex1.li3": "`HarnessSessionDO` 立即判定 `14 < 15` 拒收该帧，以错误码 `4001` 断开陈旧连接，迫使 `locus-mac-0` 降级为 `Standby` 并拉取纪元 15 的加密增量检查点，全程零冲突写入。",
  "codebar.tbCh01Lease": "json（规范 SovereigntyLease 线协议对象 — Golden Contract v03）",

  "tb.ch01.h2.tradeoffs": "1.5 设计权衡：单调隔离纪元 vs 传统多数派共识",
  "tb.ch01.to.th1": "维度",
  "tb.ch01.to.th2": "静态主从架构",
  "tb.ch01.to.th3": "Raft / Paxos 共识集群",
  "tb.ch01.to.th4": "Animus 多中心场隔离纪元",
  "tb.ch01.to.r1d": "最小故障转移节点数",
  "tb.ch01.to.r1a": "1（重启即断服）",
  "tb.ch01.to.r1b": "至少 3 台常驻在线节点",
  "tb.ch01.to.r1c": "单机（本地孪生替身）或 2+ 主机均可",
  "tb.ch01.to.r2d": "防脑裂机制",
  "tb.ch01.to.r2a": "无",
  "tb.ch01.to.r2b": "多数派任期（Term）投票",
  "tb.ch01.to.r2c": "Ed25519 单调纪元 + AEAD AAD 绑定",
  "tb.ch01.to.r3d": "NAT 与笔记本休眠耐受度",
  "tb.ch01.to.r3a": "直接中断在途回合",
  "tb.ch01.to.r3b": "低于法定人数即全局卡死",
  "tb.ch01.to.r3c": "出站 WSS + 影子瞬时升格无损切换",
  "tb.ch01.to.r4d": "运维复杂度",
  "tb.ch01.to.r4a": "低",
  "tb.ch01.to.r4b": "高（奇数集群与日志压缩）",
  "tb.ch01.to.r4c": "极低（单二进制、零外部锁服务）",

  "tb.ch01.tk1": "**Animus 多中心场**将密码学认知身份（`field_root_id`）与易逝的操作系统进程彻底解耦。",
  "tb.ch01.tk2": "七态流体角色自动机使任意合格 `Shadow` 或 `Fork` 无需重新部署即可平滑接管主权。",
  "tb.ch01.tk3": "严格单调递增的 Ed25519 **隔离纪元**即使在单机或双机 NAT 环境下也能从数学上根除脑裂写入。",
});
