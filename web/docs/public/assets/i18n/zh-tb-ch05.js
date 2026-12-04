/**
 * Textbook Chapter 5 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh05 = Object.freeze({
  "tb.ch05.kicker": "第 05 章 · 第二篇：零停机活体连续性",
  "tb.ch05.lead":
    "详解 Animus 如何在动态回环端口与真实 OS 子进程双基底上调度无上限并行替身——并以实测 **27 ms** 完成 **0 丢请求**的活体有丝分裂（Living Mitosis）热升级与 Fail-Closed 自动回滚。",
  "tb.ch05.m1": "27 ms 实测切换",
  "tb.ch05.m2": "0 丢包请求不变量",
  "tb.ch05.m3": "零僵尸 SIGTERM 回收",

  "tb.ch05.h2.substrate": "5.1 双基底无上限并行替身调度器",
  "tb.ch05.sub.p1":
    "`LocusSpawnRequest` 不设人为小规模并发上限（单次指令 `count >= 1` 至多 `65,535`）。`animus-daemon::noema::locus_node` 根据隔离需求在两种真实运行基底上实例化替身：",
  "tb.ch05.tbl.sub": "运行基底模式",
  "tb.ch05.tbl.mech": "OS 与网络绑定方式",
  "tb.ch05.tbl.use": "适用场景与生命周期",
  "tb.ch05.s1.name": "轻量级真实端口模式",
  "tb.ch05.s1.desc": "毫秒级拉起 10+ 并发替身，各自独立持有 `NoemaKeypair` 以及 `/health`、 `/noema/handshake` 与 `/noema/envelopes` 监听端点。",
  "tb.ch05.s2.name": "独立 OS 子进程模式",
  "tb.ch05.s2.desc": "提供内核级内存与崩溃隔离及真实 OS `pid`，同时兼容 Route A 多合一 `animus daemon` 与独立 `animus-daemon`。",

  "tb.ch05.h2.promote": "5.2 任意深度子替身升格 Prime 租约协议",
  "tb.ch05.pro.p1":
    "因为每个替身都携带可离线回溯至 `pk_root` 的 `LocusLineageCert` 证书链，主权晋升并不局限于深度 1 的直系子节点。任意深度 `D` 且满足 `can_promote_prime == true` 的活跃替身均可通过 `POST /api/v1/noema/loci/{locusId}/promote` 升格：调度器核验谱系链连续性与 `revocationEpoch`，将旧主转入 `Draining`，签发新 `SovereigntyLease(E + 1)` 并原子切流。",

  "tb.ch05.h2.mitosis": "5.3 七阶段零停机活体有丝分裂状态机",
  "tb.ch05.mit.p1":
    "传统守护进程升级执行 `systemctl restart` 会粗暴切断在线 SSE 流与半途中的 ACP 回合。**活体有丝分裂（Living Mitosis）**仿生细胞分裂：在触碰运行中的二进制前，先裂变出校验过的孪生影子，同步端到端加密认知检查点，在 `Epoch E+1` 将在线主权平滑移交给影子，在影子保护伞下完成主程序升级，再经全新 X25519 DH 轮换同步加密增量并于 `Epoch E+2` 回收主权。",
  "tb.ch05.fig1": "图 5.1 — 七阶段活体有丝分裂状态机（27 ms 实测切换）及候选探针失败时的 Fail-Closed 影子永驻回滚路径。",
  "tb.ch05.svg.topK": "七阶段活体有丝分裂接管（实测 27 ms 切换 · 0 丢请求）",
  "tb.ch05.svg.k1": "01 · 纪元 E",
  "tb.ch05.svg.k2": "02 · 独立端口",
  "tb.ch05.svg.k3": "03 · 加密握手 #1",
  "tb.ch05.svg.k4": "04 · 就绪探针",
  "tb.ch05.svg.k5": "05 · 纪元 E+1",
  "tb.ch05.svg.k6": "06 · 主程序原地升级",
  "tb.ch05.svg.s1": "准备锁态",
  "tb.ch05.svg.s2": "影子裂变",
  "tb.ch05.svg.s3": "加密检查点",
  "tb.ch05.svg.s4": "影子校验",
  "tb.ch05.svg.s5": "影子代主接管",
  "tb.ch05.svg.s6": "主程序候选替换与就绪探针校验",
  "tb.ch05.svg.okK": "07 · 探针就绪 → 加密增量回传（NSRP #2 DH 轮换）→ 纪元 E+2",
  "tb.ch05.svg.okT": "PrimaryReclaimed · 影子退温备 · dropped_requests = 0",
  "tb.ch05.svg.rbK": "FAIL-CLOSED 自动回滚 → 永久保留纪元 E+1",
  "tb.ch05.svg.rbT": "RolledBackToShadow · 影子永驻代主 · dropped_requests = 0",

  "tb.ch05.def1.lbl": "定义 5.1",
  "tb.ch05.def1.title": "跨语言零停机活体有丝分裂不变量",
  "tb.ch05.def1.p1":
    "在 Rust、Go、Kotlin 与 TypeScript 共享的黄金契约 `v03-noema-field-cipher.json` 中锁定：`MitosisUpgradeRun` 达成零停机当且仅当 `dropped_requests == 0` 且终态为 `PrimaryReclaimed`（于 `E+2` 升级成功）或 `RolledBackToShadow`（拒绝故障候选并由影子于 `E+1` 永驻接管）。",
  "tb.ch05.f1.lbl": "公式 5.1 — 零停机与主权连续性跨语言契约",

  "tb.ch05.h2.rollback": "5.4 Fail-Closed 自动回滚证明与零僵尸回收",
  "tb.ch05.thm1.lbl": "定理 5.1 · Fail-Closed 安全性",
  "tb.ch05.thm1.title": "候选版本故障下的零中断主权守恒证明",
  "tb.ch05.thm1.p1":
    "**命题**：若新候选二进制在阶段 6（`PrimaryUpgrading`）崩溃、未通过 `/healthz` 就绪探针或出现认知前缀哈希失配，在线请求流不会丢失任何请求且主权不出现空窗。",
  "tb.ch05.thm1.p2":
    "**证明**：主权早在阶段 5 就已通过 `SovereigntyLease(E+1)` 移交至影子替身，严格先于阶段 6 的主程序二进制变更。因为主程序唯有通过就绪探针并在阶段 7 获得 `Lease(E+2)` 才能回收主权，任何阶段 6 故障只需中止 `E+2` 跃迁即可——影子绝不交出 `Lease(E+1)`，将运行记录置为 `RolledBackToShadow`（`rolledBack = true`）并无缝继续承接 100% 流量。∎",
  "tb.ch05.reap.p1":
    "当独立 OS 子进程替身退役或守护进程关闭时，调度器执行确定性**零僵尸进程回收**：向精确子 PID 发送 `SIGTERM`，在有界宽限期内等待干净排空，仅当无响应时升级 `SIGKILL`，并无条件调用 `wait()` 彻底清除内核进程表中的 defunct 僵尸条目。",

  "tb.ch05.ex1.lbl": "演算案例 5.1",
  "tb.ch05.ex1.title": "实测 27 ms 活体有丝分裂全阶段耗时拆解",
  "tb.ch05.ex1.p1": "Linux `x86_64` 回环并发 HTTP 压测下执行 `animus noema mitosis`（`纪元 8 → 9 → 10`）的真实时序追踪：",
  "tb.ch05.ex1.li1": "**0–6 ms（阶段 1–2）**：锁定纪元 8 主替身，计算实时 `cognitivePrefixHash`，在临时端口 `127.0.0.1:41892` 绑定影子。",
  "tb.ch05.ex1.li2": "**6–14 ms（阶段 3–4）**：完成临时 X25519+Ed25519 NSRP 握手，封包 `checkpointEnvelopeId`（NSRP #1），核验影子 `/health` 状态一致性。",
  "tb.ch05.ex1.li3": "**14–21 ms（阶段 5–6）**：向影子颁发 `Lease(Epoch 9)` 成为 `ActingPrime`，在线热替换主程序并执行候选就绪校验。",
  "tb.ch05.ex1.li4": "**21–27 ms（阶段 7）**：影子触发新一轮 X25519 DH 棘轮轮换并封装 `deltaEnvelopeId`（NSRP #2），主程序合并增量并回收 `Epoch 10`。总耗时 **27 ms**，**0 丢包请求**。",
  "codebar.tbCh05Mitosis": "bash（执行真实零停机活体有丝分裂升级与故障回滚演练）",

  "tb.ch05.tk1": "双基底调度同时兼顾毫秒级临时端口替身与内核级隔离 OS 子进程（`--os-process`）及零僵尸回收。",
  "tb.ch05.tk2": "活体有丝分裂通过先向加密孪生影子移交主权再原地升级主程序，实测达成 `27 ms` 在线无缝切换。",
  "tb.ch05.tk3": "无论升级回收（`PrimaryReclaimed`）还是候选故障回退（`RolledBackToShadow`），均数学保证 `dropped_requests == 0`。",
});
