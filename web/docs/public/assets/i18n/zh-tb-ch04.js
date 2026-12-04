/**
 * Textbook Chapter 4 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh04 = Object.freeze({
  "tb.ch04.kicker": "第 04 章 · 第二篇：主权密码学协议",
  "tb.ch04.lead":
    "剖析静态 API Key 与云端代理终止 TLS 在多中心智能体中的安全破产——全面推导 **Animus Sovereign Cipher**（NSRP v1，线协议兼容常量 `noema-cipher/v1`）的离线谱系衰减、抗量子混合握手、双棘轮前向保密与中继盲零知识路由。",
  "tb.ch04.m1": "权限衰减定理 4.1",
  "tb.ch04.m2": "5 类对抗攻击拒绝",
  "tb.ch04.m3": "中继盲零知识架构",

  "tb.ch04.h2.critique": "4.1 批判静态 API Key 与代理终止 TLS",
  "tb.ch04.crit.p1":
    "传统传输层 TLS 仅保护宿主到云端反向代理或边缘 Worker 的这一跳——载荷在云端被解密进明文内存甚至落入调试日志。静态 API Key 则更加脆弱：**无前向保密**（长期密钥泄露将解开所有历史归档流量）、**无泄漏自愈能力**，且与智能体当前的认知状态及隔离纪元毫无密码学绑定。",
  "tb.ch04.crit.p2":
    "**Animus Sovereign Cipher**（以 `#![forbid(unsafe_code)]` 纯安全 Rust 实现于 `crates/animus-core/src/noema/`，线协议兼容标识 `noema-cipher/v1`）将云端中继视为完全不可信的哑转发器。所有私钥种子、DH 共享秘密、根密钥、链密钥与单次消息密钥均以 `zeroize::Zeroizing<[u8; 32]>` 包装（Drop 即清零），仅落盘于仓库外 `0700`/`0600` 密钥库。",
  "tb.ch04.fig1": "图 4.1 — Animus Sovereign Cipher（NSRP v1）：离线谱系验签、临时 X25519 + 抗量子槽位握手、双棘轮 AEAD 与中继盲 Cloudflare 转发。",
  "tb.ch04.svg.c1k": "发送替身（深度 D）",
  "tb.ch04.svg.c1t": "清零密钥库（0600）",
  "tb.ch04.svg.s1t": "1. 离线谱系证书链",
  "tb.ch04.svg.s2t": "2. X25519 + 抗量子槽位",
  "tb.ch04.svg.s3t": "3. 双棘轮 AEAD 封装",
  "tb.ch04.svg.s3s": "每 16 帧 DH 轮换 · 用后即焚",
  "tb.ch04.svg.c2k": "边缘中继 · 零解密密钥",
  "tb.ch04.svg.c2t": "严格中继盲 relayBlind: true",
  "tb.ch04.svg.r1t": "仅校验路由元数据",
  "tb.ch04.svg.r1s": "结构化日志自动脱敏密文",
  "tb.ch04.svg.r2t": "不透明密文透传",
  "tb.ch04.svg.r2l1": "永无法窥探思维链明文",
  "tb.ch04.svg.r2l2": "永无法伪造纪元或 AAD",
  "tb.ch04.svg.r2l3": "原样路由至 HarnessSessionDO",
  "tb.ch04.svg.c3k": "接收替身（深度 D'）",
  "tb.ch04.svg.c3t": "5 类对抗攻击闭环拒收",
  "tb.ch04.svg.v1": "1. 重放步序直接拒收",
  "tb.ch04.svg.v2": "2. 陈旧纪元自动隔离",
  "tb.ch04.svg.v3": "3. 认知前缀漂移拦截",
  "tb.ch04.svg.v4": "4. 跨替身串话阻断",
  "tb.ch04.svg.v5": "5. 比特篡改 MAC 失败",

  "tb.ch04.h2.lineage": "4.2 离线递归谱系证书链与权限衰减定理",
  "tb.ch04.lin.p1":
    "跨笔记本与边缘服务器并发裂变替身绝不能受限于在线 CA 的单点往返。任何持有 `can_spawn == true` 的替身均可离线签发 `LocusLineageCert`（线协议域 `noema-lineage-cert-v1`，RFC 8785 JCS 规范化），向深度 `d + 1` 的子替身递归委派身份与能力。",
  "tb.ch04.thm1.lbl": "定理 4.1 · 单调衰减与断枝吊销",
  "tb.ch04.thm1.title": "能力交集不变量与子树离线吊销完备性",
  "tb.ch04.thm1.p1":
    "设能力掩码 `caps(L) ∈ {0, 1}^5` 表示五维布尔向量 `(can_spawn, can_promote_prime, can_read_memory, can_mutate_code, can_hot_upgrade)`。对于对照 `pk_root` 离线校验通过的任意委派链 `L_0 → L_1 → ... → L_k`：",
  "tb.ch04.thm1.p2":
    "**衰减不变量**：每一跳必须满足 `caps(L_i) == caps(L_i) ∩ caps(L_{i-1})`（即 `caps(L_i) ⊆ caps(L_{i-1})`）。对深度 `k` 施以数学归纳即得 `caps(L_k) ⊆ caps(L_0)`：任意受攻陷的子/孙替身均无法自我提权。此外，仅需递增 `min_revocation_epoch`，所有 `revocation_epoch < min_revocation_epoch` 的分支证书即可在 O(depth) 时间内离线整枝吊销。∎",

  "tb.ch04.h2.ratchet": "4.3 双向临时 X25519 + 抗量子混合槽与双棘轮",
  "tb.ch04.rat.p1":
    "会话建立采用双向认证两步握手（`NoemaHandshakeInit` / `NoemaHandshakeAck`），将 Ed25519 谱系链验签、临时 X25519 密钥交换与显式预留的后量子 KEM 槽位（`hybrid_pq_kem_slot = \"ml-kem-768-slot-reserved\"`）共同注入 HKDF-SHA256 摘要，确保未来平滑叠加 ML-KEM-768 混合抗量子而不破坏任何线协议契约。",
  "tb.ch04.f1.lbl": "公式 4.1 — 定向会话密钥派生与双棘轮演进",

  "tb.ch04.h2.aad": "4.4 认知前缀 AEAD AAD 绑定公式与 5 类对抗攻击证明",
  "tb.ch04.aad.p1":
    "仅对密文本体加密在多智能体场景中远远不够：攻击者仍可能截取纪元 14 或只读 Fork 的合法密文重放给纪元 15 的 Prime。Animus 将完整认知与路由上下文强制绑入 ChaCha20-Poly1305 附加认证数据（`noema-envelope-aad-v1`）：",
  "tb.ch04.f2.lbl": "公式 4.2 — 认知上下文 AEAD 附加认证数据（AAD）绑定",
  "tb.ch04.att.th1": "对抗攻击类型",
  "tb.ch04.att.th2": "密码学阻断机制",
  "tb.ch04.att.th3": "自检实证项",
  "tb.ch04.att.r1a": "1. 信封重放攻击",
  "tb.ch04.att.r1b": "严格单调 `ratchetStep` 窗口（乱序容忍 ≤ 64，已消费消息密钥立即 `Zeroize`）",
  "tb.ch04.att.r2a": "2. 陈旧隔离纪元注入",
  "tb.ch04.att.r2b": "解密前校验 `fencingEpoch < min_accepted_epoch` 拒收，且纪元已绑定 AAD",
  "tb.ch04.att.r3a": "3. 认知前缀漂移注入",
  "tb.ch04.att.r3b": "64 位十六进制 `cognitivePrefixHash` 不一致将直接击穿 Poly1305 MAC",
  "tb.ch04.att.r4a": "4. 跨替身串话 / 错路由",
  "tb.ch04.att.r4b": "篡改 `senderLocusId` 或 `receiverLocusId` 导致规范 JCS AAD 验签失败",
  "tb.ch04.att.r5a": "5. 密文 / AAD 比特篡改",
  "tb.ch04.att.r5b": "128 位 Poly1305 标签恒定时间校验 fail-closed 拒收",

  "tb.ch04.h2.relay": "4.5 Cloudflare 中继盲零知识路由",
  "tb.ch04.rb.p1":
    "在 `web/app/src/worker/routes/noema.ts` 与 `do/session/noema-relay.ts` 中，Cloudflare Workers 边缘路由强制执行零知识边界：仅检验明文路由元数据（`protocol == \"noema-cipher/v1\"`、64 位十六进制 `cognitivePrefixHash` 与 `aadDigestHex` 及目标主机/替身 ID），原样透传不透明 `ciphertextB64` 至对应 `HarnessSessionDO`，回执恒返回 `relayBlind: true`，并在全部日志中自动脱敏 `ciphertextB64` 与 `nonceB64`。即便边缘全盘失守，也无法还原历史或未来任何思维链。",

  "tb.ch04.ex1.lbl": "演算案例 4.1",
  "tb.ch04.ex1.title": "深度 2 分叉替身经由 Cloudflare 跨机封包与篡改探测",
  "tb.ch04.ex1.p1": "设 `Prime`（深度 0，五项权限全为 `true`）委派 `Shadow`（深度 1，`can_hot_upgrade = false`），再由 `Shadow` 委派 `Fork-7`（深度 2，`can_promote_prime = false, can_mutate_code = false`）：",
  "tb.ch04.ex1.li1": "**衰减检验**：`Fork-7 ⊆ Shadow ⊆ Prime` 在全部 5 比特位成立，且 `revocationEpoch = 3 >= min(3)`。",
  "tb.ch04.ex1.li2": "**封包与中继盲转发**：`Fork-7` 在 `ratchetStep = 16`（自动触发 X25519 DH 棘轮轮换）封装 412 字节认知增量，产出 428 字节 ChaCha20-Poly1305 密文（412 B + 16 B MAC），Cloudflare 以 `relayBlind: true` 原样转发。",
  "tb.ch04.ex1.li3": "**篡改拦截**：若中间人将 `fencingEpoch` 从 `15` 改为 `14` 或翻转密文任意 1 比特，`Prime` 重算 `AAD` 后 Poly1305 恒定时间验签失败，直接丢弃报文且绝不推进棘轮状态。",
  "codebar.tbCh04Selftest": "bash（本地零网络执行 5 类对抗攻击自检）",

  "tb.ch04.tk1": "离线 Ed25519 `LocusLineageCert` 证书链无需在线 CA 即可在数学上强制权限单调衰减（`child ⊆ parent`）与断枝吊销。",
  "tb.ch04.tk2": "临时 X25519 + `ml-kem-768-slot-reserved` + 带 `Zeroize` 的 ChaCha20-Poly1305 双棘轮同时提供前向保密与泄漏自愈。",
  "tb.ch04.tk3": "将 `cognitivePrefixHash`、`fencingEpoch` 与替身标识绑入 AEAD AAD，可闭环阻断 5 类对抗攻击并保持 Cloudflare 严格 `relayBlind: true`。",
});
