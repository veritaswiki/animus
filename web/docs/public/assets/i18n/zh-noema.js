/**
 * Animus Field & Sovereign Cipher (`/docs/noema/`) reference page zh-CN catalog.
 */
export const zhNoema = Object.freeze({
  "noema.tbBanner.body": "线协议兼容常量（如 `noema-cipher/v1` 与 `/api/noema/*`）保持完整向后兼容。形式化证明与演算案例请参阅：",
  "noema.tbBanner.l1": "第 1 章（Animus 多中心场）",
  "noema.tbBanner.l2": "第 4 章（NSRP v1 密码学）",
  "noema.tbBanner.l3": "第 5 章（活体有丝分裂）",

  "noema.h1": "Animus 多中心场与主权加密（`NSRP v1`）",
  "noema.lead":
    "Animus 不再将 AI 运行时视为绑定在单台机器和静态密钥上的脆弱守护进程，而是通过 **Animus 多中心场（Animus Field）**建模为多中心自主智能场：同一连续密码学身份投射至任意并行**主权替身（Loci）**，经由**活体有丝分裂（Living Mitosis）**完成零停机在线升级，并由 **Animus 主权加密**（NSRP v1，线协议兼容标识 `noema-cipher/v1`）全程提供中继盲端到端保护。",

  "noema.svg.col1.kicker": "ANIMUS 多中心场 · 根主替身",
  "noema.svg.col1.title": "Animus 主替身（深度 0）",
  "noema.svg.col1.sub": "主权租约 · 隔离纪元 #N",
  "noema.svg.col1.c1.title": "离线 Ed25519 谱系证书",
  "noema.svg.col1.c1.l1": "能力单调递减授权",
  "noema.svg.col1.c1.l2": "无上限并行分叉（1..N）",
  "noema.svg.col1.c2.title": "Animus 主权加密（NSRP v1）",
  "noema.svg.col1.c2.l1": "临时 X25519 + 双棘轮保密",
  "noema.svg.col1.c2.l2": "ChaCha20-Poly1305 认知 AAD",

  "noema.svg.col2.kicker": "Cloudflare Workers + DO 中继",
  "noema.svg.col2.title": "严格中继盲路由器",
  "noema.svg.col2.sub": "零解密密钥 · relayBlind: true",
  "noema.svg.col2.c1.title": "不透明密文信封路由",
  "noema.svg.col2.c1.l1": "校验协议头与 64 位前缀哈希",
  "noema.svg.col2.c1.l2": "原样透传密文永不解密",
  "noema.svg.col2.c2.title": "零信任人工主权门禁",
  "noema.svg.col2.c2.l1": "CF Access 受控裂变与晋升",
  "noema.svg.col2.c2.l2": "RFC 9457 诊断与链路追踪",

  "noema.svg.col3.kicker": "活体有丝分裂 · 零丢包",
  "noema.svg.col3.title": "影子与并行替身",
  "noema.svg.col3.sub": "瞬时代主故障接管",
  "noema.svg.col3.c1.title": "1. 影子裂变与加密检查点",
  "noema.svg.col3.c1.l1": "2. 授予代主租约（纪元 N+1）",
  "noema.svg.col3.c1.l2": "3. 在线热替换主程序二进制",
  "noema.svg.col3.c2.title": "4. 增量回传与回收（N+2）",
  "noema.svg.col3.c2.l1": "探针失败 → 自动回滚至影子",
  "noema.svg.col3.c2.l2": "零丢包请求不变量保障",

  "noema.h2.field": "1. Animus 多中心场哲学与流动主权",
  "noema.field.p1":
    "传统智能体编排器硬编码了静态主从层级：主节点一旦重启或升级，活跃会话便立即中断；工作节点一旦状态分叉，脑裂写入就会污染共享记忆。Animus 用锚定在严格单调递增**隔离纪元（Fencing Epochs）**之上的**流动主权（Fluid Sovereignty）**取代僵化主从：",
  "noema.tbl.role": "替身角色",
  "noema.tbl.sovereign": "主权持有",
  "noema.tbl.purpose": "在 Animus 多中心场中的职责",
  "noema.role.prime": "持有最高隔离纪元下的有效 `SovereigntyLease`，负责协调状态写入与谱系授权签发。",
  "noema.role.actingPrime": "临时主权代管者（通常由已校验的影子替身在活体有丝分裂或自动故障接管期间担任）。",
  "noema.role.shadow": "通过端到端加密认知检查点实时同步的热备化身，随时可瞬时零停机晋升为主节点。",
  "noema.role.fork": "权限经单调衰减的并行认知分支，用于隔离编码、独立校验或多路径探索。",
  "noema.role.standby": "将主权平稳交还给升级后的主节点后转入温备待命的已校验替身。",
  "noema.role.draining": "在优雅退役或主权移交前，有序收尾所有在途会话回合。",
  "noema.role.retired": "已安全下线并移出活跃并行路由表的退役替身。",
  "noema.callout.epoch.title": "单调隔离纪元不变量",
  "noema.callout.epoch.body":
    "每次主权转移都会签发一份经 Ed25519 签名的 `SovereigntyLease`（线协议域分隔符 `noema-sovereignty-lease-v1`）并严格递增 `fencingEpoch`。任何携带旧纪元的陈旧守护进程或被替代替身都会被自动隔离拦截——无需中心锁服务器即可根除脑裂写入。",

  "noema.h2.loci": "2. 无上限并行替身与离线谱系授权",
  "noema.loci.p1":
    "Animus 多中心场不对并行替身设置**人为的小规模硬上限**（单次裂变指令支持 `count >= 1` 至多 65,535 个替身）。任何具备 `canSpawn = true` 权限的替身均可在本地或跨已注册 Mesh 主机，使用**离线 Ed25519 谱系证书**（`LocusLineageCert`，线协议域 `noema-lineage-cert-v1`）派生子分叉或影子替身：",
  "noema.loci.li1":
    "**能力单调衰减**：每份委派证书在 `canSpawn`、`canPromotePrime`、`canReadMemory`、`canMutateCode` 与 `canHotUpgrade` 五项能力上必须满足 `isCapabilitySubset(child, parent)`，任何越权提权在验签阶段即被数学级阻断。",
  "noema.loci.li2": "**零在线 CA 瓶颈**：对等节点仅凭场根公钥与 `revocationEpoch` 即可完全离线验证任意深度的谱系证书链。",
  "noema.loci.li3":
    "**流动主权晋升**：任意持有 `canPromotePrime = true` 的活跃替身均可通过 `POST /api/noema/loci/:locusId/promote` 一键晋升为 `Prime`，同时平滑排空旧主节点。",

  "noema.h2.mitosis": "3. Living Mitosis — 零停机影子接管热升级",
  "noema.mitosis.p1":
    "传统重启守护进程以替换新二进制的方式必然打断正在进行的智能体回合。**活体有丝分裂（Living Mitosis）**像生物细胞分裂一样在 `27 ms` 内完成在线升级：先裂变出经校验的孪生影子，将在线主权移交至影子后再原地升级原主程序，随后同步加密增量状态并收回主权——严格保障 `droppedRequests === 0`：",
  "noema.mitosis.li1": "**`preparing` → `shadow_spawning`**：对当前认知工作帧打快照，并签发权限衰减的 `LocusLineageCert` 启动热备影子替身。",
  "noema.mitosis.li2": "**`checkpoint_streaming` → `shadow_verifying`**：经由中继流式传输端到端加密的 `NoemaSealedEnvelope` 检查点，影子替身核验 `cognitivePrefixHash` 与会话状态一致性。",
  "noema.mitosis.li3": "**`shadow_acting_prime`**：向影子替身颁发 `Epoch N+1` 的 `SovereigntyLease`，由其 100% 承接在线流量，原主节点进入排空态。",
  "noema.mitosis.li4": "**`primary_upgrading`**：在影子替身持续无中断处理全部请求的同时，原子替换并拉起升级后的主程序二进制。",
  "noema.mitosis.li5": "**`delta_sync_back` → `primary_reclaimed`**：将加密增量状态回传至新主程序，通过就绪探针检验后在 `Epoch N+2` 回收主权，全程实现 **0 丢包请求**。",
  "noema.mitosis.li6": "**自动故障回退（`rolled_back_to_shadow`）**：若新候选版本未通过就绪检查，主程序立即中止晋升并由影子替身无缝保持 `ActingPrime` 状态——同样保障 **0 丢包请求**。",

  "noema.h2.cipher": "4. Animus 主权加密（`NSRP v1` / `noema-cipher/v1`）",
  "noema.cipher.p1":
    "在多中心云中继体系下，静态共享密钥与长效 Bearer 令牌极易失效——任何中间代理或泄露的长期密钥都会暴露历史与未来的全部思维链。**Animus 主权加密**（NSRP v1 — Noetic Sovereign Ratchet Protocol，线协议标识 `noema-cipher/v1`）从第一性原理彻底消除静态加密密钥：",
  "noema.cipher.li1":
    "**离线谱系 + 临时 X25519 + 抗量子预留槽**：对等节点基于 Ed25519 `LocusLineageCert` 证书链双向认证（`noema-handshake-init-v1` / `noema-handshake-ack-v1`），通过临时 X25519 密钥交换与 HKDF-SHA256 派生会话密钥，并显式预留后量子混合 KEM 槽位（`ml-kem-768-slot-reserved`）。",
  "noema.cipher.li2": "**双棘轮前向保密与泄露自愈**：每条认知密文信封都严格递增 `ratchetStep` 并按需轮换 `dhRatchetPkB64`，同时保障前向保密与单次密钥泄露后的自动恢复。",
  "noema.cipher.li3":
    "**认知 AAD 强绑定（`noema-envelope-aad-v1`）**：ChaCha20-Poly1305 AEAD（96 位随机数）对 RFC 8785 JCS 规范化 AAD 进行认证，强制绑定 `protocol`、`envelopeId`、`fieldRootId`、`sessionId`、`senderLocusId`、`receiverLocusId`、`fencingEpoch`、`ratchetStep`、`cognitivePrefixHash`（64 位十六进制）、`taskLineageHash` 与 `sentAt`。篡改路由、纪元或认知上下文均会立即触发 Poly1305 验签失败。",
  "noema.cipher.li4":
    "**严格中继盲 Cloudflare 路由（`relayBlind: true`）**：Cloudflare Workers 与 Durable Objects 仅校验信封协议头并将不透明的 `ciphertextB64` 转发至归属主机的 `HarnessSessionDO`。中继层**永不持有解密密钥**、永不执行解密，并在所有结构化日志中自动脱敏 `ciphertextB64` 与 `nonceB64`。",

  "noema.h2.api": "5. Animus 多中心场中继与控制面接口",
  "noema.api.th.endpoint": "接口路径（向后兼容 `/api/v1/noema/*` 别名）",
  "noema.api.th.auth": "鉴权策略",
  "noema.api.th.resp": "核心职责",
  "noema.api.auth.human": "人工 CF Access",
  "noema.api.auth.humanOrPeer": "人工 CF Access 或对等 Ed25519 JWT + ACL",
  "noema.api.auth.humanOnly": "仅限人工 CF Access",
  "noema.api.r1": "聚合在线多中心场拓扑、当前隔离纪元、活跃替身与活体有丝分裂进度",
  "noema.api.r2": "校验协议头并以中继盲模式（`relayBlind: true`）原样透传不透明 `NoemaSealedEnvelope`",
  "noema.api.r3": "按衰减谱系证书并行裂变 `1..N` 个分叉或影子替身",
  "noema.api.r4": "在严格单调递增的隔离纪元租约下将合格替身晋升为 Prime 主节点",
  "noema.api.r5": "优雅排空并将非主权替身移出活跃并行路由场",
  "noema.api.r6": "触发活体有丝分裂零停机热升级，或执行候选失败自动回滚演练",
});
