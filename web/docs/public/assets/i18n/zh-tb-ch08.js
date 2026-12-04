/**
 * Textbook Chapter 8 Simplified Chinese (zh-CN) catalog.
 */
export const zhTbCh08 = Object.freeze({
  "tb.ch08.kicker": "第 08 章 · 第三篇：供应链安全与生产运维",
  "tb.ch08.lead":
    "系统呈现 Animus 从源码提交 SHA 到终端设备的全链路安全加固：`dev`/`stable` 物理隔离矩阵、**2.62 MiB** Route A `zstd -19` 瘦身分发、**零 `unsafe`** Rust 内核 `peer_cred()` 鉴权、本地 DNS 重绑定防御与 N-1 一键原子回滚。",
  "tb.ch08.m1": "2.62 MiB Rust zstd -19",
  "tb.ch08.m2": "0 unsafe Rust",
  "tb.ch08.m3": "40 位 SHA + CycloneDX 1.5",

  "tb.ch08.h2.channels": "8.1 `dev` 与 `stable` 物理双通道隔离矩阵",
  "tb.ch08.ch.p1":
    "将开发实验与日常生产混跑在同一套套接字、配置目录或应用包名下，终将导致生产密钥损坏或在线会话意外中断。Animus 在进程启动瞬间即由 `ChannelSpec::ensure_isolated` 强制实施**物理边界隔离**：",
  "tb.ch08.fig1": "图 8.1 — 双通道物理隔离、零 unsafe 本机纵深防线与可验证供应链发布流水线。",
  "tb.ch08.svg.c1k": "双通道物理隔离",
  "tb.ch08.svg.devS": "Animus Dev.app / APK",
  "tb.ch08.svg.stbS": "签名标签 + N-1 原子回滚",
  "tb.ch08.svg.c2k": "零 UNSAFE 本地纵深防线",
  "tb.ch08.svg.d1t": "0600 UDS peer_cred()",
  "tb.ch08.svg.d1s": "内核 UID 核验 · 0 unsafe",
  "tb.ch08.svg.d2t": "启动级 0600 Bearer 令牌",
  "tb.ch08.svg.d2s": "恒定时间异或比对防侧信道",
  "tb.ch08.svg.d3t": "DNS 重绑定与 CSRF 防护",
  "tb.ch08.svg.d3s": "回环 Host + Origin 双校验",
  "tb.ch08.svg.c3k": "供应链可信发布流水线",
  "tb.ch08.svg.p1": "1. 40 位 SHA 锁定工作流",
  "tb.ch08.svg.p2": "2. Route A 多合一 + zstd -19",
  "tb.ch08.svg.p3": "3. CycloneDX 1.5 + SHA256SUMS",
  "tb.ch08.svg.p4": "4. N-1 原子回滚 + launchctl",

  "tb.ch08.tbl.dim": "物理边界维度",
  "tb.ch08.r1": "配置根目录（`0700`）",
  "tb.ch08.r2": "本地 HTTP/2 + SSE 端口",
  "tb.ch08.r3": "Unix 域套接字（`0600`）",
  "tb.ch08.r4": "macOS 与 Android 包标识",
  "tb.ch08.r5": "系统服务单元 / LaunchAgent",

  "tb.ch08.h2.supply": "8.2 Route A 多合一、`zstd -19` 极限瘦身、CycloneDX 1.5 SBOM 与 40 位 SHA",
  "tb.ch08.sup.p1":
    "将 CLI 与守护进程拆为两个独立二进制会让 Tokio、Axum、TLS 与协议表重复链接两份。**Route A 多合一（Multicall）**通过单一开启 LTO 剥离符号的 `animus` 按 `argv[0]` 分发（搭配相对符号链接 `animus-daemon -> animus`），同时保留独立 `1.36 ms` 零异步 `animus-hook`——在 `zstd -19` 极限压缩下全量 Rust 发行包仅 **2.62 MiB**。",
  "tb.ch08.sup.li1":
    "**40 位提交 SHA 锁定（门禁 11）**：`.github/workflows/*.yml` 中每条外部 `uses:` 均严格锁定至不可变的 40 位十六进制 Git 提交 SHA（绝不使用可变 `@v4` 标签），彻底封堵上游标签劫持。",
  "tb.ch08.sup.li2":
    "**CycloneDX 1.5 SBOM 与 `SHA256SUMS`**：每次正式发版均生成涵盖 Rust、Go、Android 与 Web 全组件的 `animus-vX.Y.Z-sbom.cdx.json`，并将全部归档包、`Animus.app`、`Animus.apk` 与 SBOM 纳入统一 `SHA256SUMS` 校验清单。",

  "tb.ch08.h2.perimeter": "8.3 零 `unsafe` 的本机纵深安全防线",
  "tb.ch08.per.p1":
    "即便仅监听回环地址的守护进程，也面临多用户主机越权、恶意网页对 `127.0.0.1:17420` 发起 DNS 重绑定以及跨站 POST CSRF 三类威胁。全仓 Rust 强制声明 `#![forbid(unsafe_code)]`（门禁 9），并在 `crates/animus-daemon/src/{server,security_mw}.rs` 构建三层本机防御：",
  "tb.ch08.def1.lbl": "定义 8.1",
  "tb.ch08.def1.title": "零 unsafe UDS peer_cred() + 启动级 Bearer + DNS/CSRF 中间件",
  "tb.ch08.def1.li1":
    "**内核 `peer_cred()` UID 核验**：每个接入的 Unix 域套接字流调用安全 Rust `stream.peer_cred()`（零 `unsafe`），仅当内核返回 `cred.uid() == expected_uid` 时挂载 `UdsTransportVerified` 扩展，否则直接断连并记审计日志。",
  "tb.ch08.def1.li2":
    "**启动级 `0600` Bearer 令牌**：守护进程每次启动随机生成高熵令牌并原子写入 `<profile>/run/daemon.token`（`0600`），TCP 请求经零 `unsafe` 恒定时间异或函数（`constant_time_eq`）校验。",
  "tb.ch08.def1.li3":
    "**DNS 重绑定与 CSRF 防护**：拒绝一切非 `{127.0.0.1, localhost, [::1], animus.local}` 的 `Host` 头，拦截非回环 `Origin` 与 `Sec-Fetch-Site: cross-site`，限制请求体 ≤ `2 MiB`，并统一注入 `X-Frame-Options: DENY` 与 W3C `traceparent`。",
  "tb.ch08.f1.lbl": "公式 8.1 — 零 unsafe 本机请求准入谓词",

  "tb.ch08.h2.rollback": "8.4 N-1 原子回滚与 `launchctl kickstart -k` 确定性恢复",
  "tb.ch08.thm1.lbl": "不变量 8.1 · 单命令秒级恢复",
  "tb.ch08.thm1.title": "非破坏性 N-1 原子升级与回滚保证",
  "tb.ch08.thm1.p1":
    "在替换任何生产二进制或 macOS 应用包前，`scripts/install-stable-macos.sh` 先校验 `SHA256SUMS` 与 `codesign --verify --deep --strict`，将 `config.toml` 与旧版二进制备份至 `$HOME/.animus/backups/`，并将上一版应用移存为 `/Applications/Animus.prev.app`。执行 `--rollback` 可原子还原应用、二进制与配置，随后通过 `launchctl kickstart -k gui/$(id -u)/wiki.veritas.animus.daemon` 立即恢复服务，全程零干扰 `Animus Dev.app` 与 `~/.animus-dev/`。∎",

  "tb.ch08.ex1.lbl": "演算案例 8.1",
  "tb.ch08.ex1.title": "阻断恶意浏览器标签页的 DNS 重绑定与 CSRF 攻击",
  "tb.ch08.ex1.p1": "设攻击域名 `evil.example.com` 将 A 记录重绑定至 `127.0.0.1` 并在浏览器发起 `fetch(\"http://evil.example.com:17420/api/v1/hot-reload\", { method: \"POST\" })`：",
  "tb.ch08.ex1.li1": "`security_mw.rs` 检出 `Host: evil.example.com:17420` 未通过 `is_loopback_host()`，在路由分发前即以 `403 Forbidden` 截断。",
  "tb.ch08.ex1.li2":
    "即便跨站页面直接请求 `http://127.0.0.1:17420`，`Origin: https://evil.example.com` 与 `Sec-Fetch-Site: cross-site` 亦立即触发 CSRF 拒收，且恶意页无法读取 `0600` 权限的 `~/.animus/run/daemon.token`。三道防线独立 Fail-Closed。",
  "codebar.tbCh08Ops": "bash（校验发行包摘要、macOS N-1 原子回滚与 LaunchAgent 确定性重启）",

  "tb.ch08.tk1": "`dev` 与 `stable` 的物理双通道隔离彻底消除了 macOS、Android 与 Linux 上的跨通道污染风险。",
  "tb.ch08.tk2": "Route A 多合一 + `zstd -19`（`2.62 MiB`）、40 位 SHA 锁定工作流与 CycloneDX 1.5 SBOM 构建了紧凑可审计的软件供应链。",
  "tb.ch08.tk3": "零 `unsafe` UDS `peer_cred()`、启动级 `0600` Bearer、DNS 重绑定/CSRF 防线与 N-1 原子回滚使 Animus 开箱达到生产运维标准。",
});
