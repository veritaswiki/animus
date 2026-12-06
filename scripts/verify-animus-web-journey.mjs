#!/usr/bin/env node
/**
 * Real Headless Chrome Dual-State Interactive Journey Gate for Animus Web UI.
 * Zero external npm deps (uses Node 22 built-in WebSocket + raw Chrome CDP).
 *
 * Verifies:
 *   1. animus-live (read-only API mock or live daemon) @ 1440x900 & 390x844 (2x DPR)
 *   2. animus-demo (?demo=1) @ 1440x900 & 390x844 (2x DPR)
 *   3. animus-offline-503 (Anti-Rot Gate #6 bounded degradation, spinners=0, CLS < 0.05)
 *   4. Desktop sidebar/workbench collapse round-trip (CLS < 0.05, overlaps=0, oob=0)
 *   5. 3x multi-click tolerance (zero edit hijack / route jump)
 *   6. Zero implicit demo-fixture pollution in default live mode
 *   7. Guaranteed Chrome cleanup (zero orphaned Chrome processes)
 */
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");
const DIST_DIR = path.join(REPO_ROOT, "web", "app", "dist");

const args = process.argv.slice(2);
let screenshotsDir = null;
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--screenshots-dir" && args[i + 1]) {
    screenshotsDir = path.resolve(args[++i]);
  }
}

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json; charset=utf-8",
  ".woff2": "font/woff2",
  ".ico": "image/x-icon",
};

const delay = (ms) => new Promise((r) => setTimeout(r, ms));

function findChrome() {
  for (const bin of [
    process.env.CHROME_BIN,
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ]) {
    if (bin && fs.existsSync(bin)) return bin;
  }
  throw new Error("No Chrome/Chromium binary found (set CHROME_BIN)");
}

class CdpClient {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    this.listeners = new Map();
    this.sessionId = undefined;
    ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(String(ev.data));
      if (msg.id) {
        const p = this.pending.get(msg.id);
        if (!p) return;
        this.pending.delete(msg.id);
        if (msg.error) p.reject(new Error(`${msg.error.message} (${msg.error.code})`));
        else p.resolve(msg.result);
      } else if (msg.method) {
        for (const fn of this.listeners.get(msg.method) || []) fn(msg.params, msg.sessionId);
      }
    });
  }
  static connect(wsUrl) {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(wsUrl);
      ws.addEventListener("open", () => resolve(new CdpClient(ws)), { once: true });
      ws.addEventListener("error", (e) => reject(new Error(`CDP WS error: ${e.message || e}`)), { once: true });
    });
  }
  on(method, fn) {
    if (!this.listeners.has(method)) this.listeners.set(method, []);
    this.listeners.get(method).push(fn);
  }
  send(method, params = {}, sessionId = this.sessionId) {
    const id = this.nextId++;
    const payload = sessionId ? { id, method, params, sessionId } : { id, method, params };
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify(payload));
    });
  }
  close() {
    try { this.ws.close(); } catch {}
  }
}

async function launchChrome() {
  const bin = findChrome();
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "animus-journey-cdp-"));
  const child = spawn(
    bin,
    [
      "--headless=new",
      "--no-sandbox",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      "--no-first-run",
      "--no-default-browser-check",
      "--remote-debugging-port=0",
      `--user-data-dir=${userDataDir}`,
      "about:blank",
    ],
    { detached: process.platform !== "win32", stdio: ["ignore", "ignore", "pipe"] }
  );

  const browserWs = await new Promise((resolve, reject) => {
    let stderr = "";
    const timer = setTimeout(() => reject(new Error(`Chrome startup timeout:\n${stderr}`)), 20000);
    child.stderr.on("data", (chunk) => {
      stderr += chunk.toString();
      const m = stderr.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Chrome exited early (${code}):\n${stderr}`));
    });
  });

  return { child, userDataDir, browserWs };
}

async function closeChrome(chrome) {
  if (!chrome) return;
  const { child, userDataDir } = chrome;
  if (child && child.exitCode === null && child.signalCode === null) {
    await new Promise((resolve) => {
      const killGrp = (sig) => {
        try { process.kill(-child.pid, sig); } catch { try { child.kill(sig); } catch {} }
      };
      const t = setTimeout(() => { killGrp("SIGKILL"); resolve(); }, 3000);
      child.once("exit", () => { clearTimeout(t); resolve(); });
      killGrp("SIGTERM");
    });
  }
  try { fs.rmSync(userDataDir, { recursive: true, force: true }); } catch {}
}

function startStaticServer() {
  let mode = "live"; // "live" | "empty" | "offline"
  const srv = http.createServer((req, res) => {
    const u = new URL(req.url, "http://127.0.0.1");
    if (u.pathname.startsWith("/api/") || u.pathname === "/events") {
      if (mode === "offline") {
        res.writeHead(503, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ error: "offline_simulated" }));
        return;
      }
      res.writeHead(200, { "Content-Type": "application/json" });
      if (u.pathname === "/api/v1/health") {
        res.end(JSON.stringify({ status: "ok", version: "0.6.1" }));
        return;
      }
      if (u.pathname === "/api/v1/preferences") {
        res.end(JSON.stringify({ inspectorVisible: true, locale: "en", theme: "auto" }));
        return;
      }
      if (u.pathname === "/api/v1/harnesses" || u.pathname === "/api/v1/hosts") {
        if (mode === "empty") {
          res.end(JSON.stringify({ harnesses: [] }));
          return;
        }
        res.end(JSON.stringify({
          harnesses: [{
            hostId: "animus-journey-host",
            hostname: "animus-journey-host",
            channel: "stable",
            online: true,
            agents: [{ id: "antigravity", name: "Antigravity", available: true, status: "ready" }],
          }],
        }));
        return;
      }
      res.end(JSON.stringify({ items: [], sessions: [], approvals: [], tasks: [] }));
      return;
    }
    let fp = path.join(DIST_DIR, u.pathname === "/" ? "index.html" : u.pathname);
    if (!fp.startsWith(DIST_DIR)) { res.writeHead(403); res.end(); return; }
    if (fs.existsSync(fp) && fs.statSync(fp).isDirectory()) fp = path.join(fp, "index.html");
    if (!fs.existsSync(fp)) fp = path.join(DIST_DIR, "index.html");
    res.writeHead(200, { "Content-Type": MIME[path.extname(fp)] || "application/octet-stream" });
    fs.createReadStream(fp).pipe(res);
  });

  return new Promise((resolve) => {
    srv.listen(0, "127.0.0.1", () => {
      resolve({
        server: srv,
        url: `http://127.0.0.1:${srv.address().port}`,
        setMode: (m) => { mode = m; },
      });
    });
  });
}

const CLS_INIT = `
  window.__JOURNEY_CLS__ = 0;
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (!e.hadRecentInput) window.__JOURNEY_CLS__ += e.value;
      }
    }).observe({ type: "layout-shift", buffered: true });
  } catch {}
`;

const SNAP_JS = `(() => {
  const vw = window.innerWidth;
  const docEl = document.documentElement;
  const isVisible = (el) => {
    const s = getComputedStyle(el);
    if (s.display === "none" || s.visibility === "hidden" || parseFloat(s.opacity) === 0) return false;
    const r = el.getBoundingClientRect();
    return r.width > 4 && r.height > 4;
  };
  const navItems = [...document.querySelectorAll("nav a, nav button, [role=tab], header button, header a, aside button")].filter(isVisible);
  const overlaps = [];
  const oob = [];
  for (let i = 0; i < navItems.length; i++) {
    const a = navItems[i].getBoundingClientRect();
    if (a.right > vw + 2 || a.left < -2) {
      oob.push((navItems[i].textContent || navItems[i].getAttribute("aria-label") || navItems[i].id).trim().slice(0, 24));
    }
    for (let j = i + 1; j < navItems.length; j++) {
      if (navItems[i].contains(navItems[j]) || navItems[j].contains(navItems[i])) continue;
      const b = navItems[j].getBoundingClientRect();
      if (Math.min(a.right, b.right) - Math.max(a.left, b.left) > 4 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 4) {
        overlaps.push([
          (navItems[i].textContent || navItems[i].id).trim().slice(0, 18),
          (navItems[j].textContent || navItems[j].id).trim().slice(0, 18),
        ]);
      }
    }
  }
  const mainEl = document.querySelector("main") || document.body;
  const asideEls = [...document.querySelectorAll("aside")].filter(isVisible);
  const spinners = [...document.querySelectorAll("[class*=spin], [class*=loading], [role=progressbar], .animate-spin")].filter(isVisible).length;
  const banner = document.querySelector("#app-banner");
  const bannerVisible = !!(banner && isVisible(banner));
  const bannerText = bannerVisible ? (banner.innerText || "").replace(/\s+/g, " ").trim().slice(0, 120) : "";
  const demoBtn = document.querySelector("#demo-toggle-btn");
  const badLabelRe = /sess-undefined|\\bundefined\\b|^\\s*·\\s+No ready agent/i;
  const badLabels = [];
  const bodyLines = (document.body.innerText || "").split(/\\r?\\n/).map((s) => s.trim()).filter(Boolean);
  for (const line of bodyLines) {
    if (badLabelRe.test(line)) badLabels.push(line.slice(0, 80));
  }
  for (const opt of document.querySelectorAll("option")) {
    const txt = (opt.textContent || "").trim();
    if (badLabelRe.test(txt)) badLabels.push("option:" + txt.slice(0, 80));
  }
  return {
    vw,
    overflowX: docEl.scrollWidth - docEl.clientWidth,
    cls: Number((window.__JOURNEY_CLS__ || 0).toFixed(4)),
    mainRatio: Number((mainEl.getBoundingClientRect().width / vw).toFixed(2)),
    maxAsideWidth: Math.round(asideEls.reduce((m, el) => Math.max(m, el.getBoundingClientRect().width), 0)),
    overlapsCount: overlaps.length,
    overlaps: overlaps.slice(0, 4),
    oobCount: oob.length,
    oob: oob.slice(0, 4),
    spinners,
    bannerVisible,
    bannerText,
    demoActive: !!(demoBtn && /exit demo/i.test(demoBtn.textContent || "")),
    badLabelsCount: badLabels.length,
    badLabels: badLabels.slice(0, 6),
  };
})()`;

async function openTab(browserWs, vp) {
  const client = await CdpClient.connect(browserWs);
  const { targetId } = await client.send("Target.createTarget", { url: "about:blank" }, undefined);
  const { sessionId } = await client.send("Target.attachToTarget", { targetId, flatten: true }, undefined);
  client.sessionId = sessionId;

  const consoleErrors = [];
  client.on("Runtime.exceptionThrown", (p, sid) => {
    if (sid && sid !== sessionId) return;
    consoleErrors.push(p?.exceptionDetails?.exception?.description || p?.exceptionDetails?.text || "exception");
  });
  client.on("Runtime.consoleAPICalled", (p, sid) => {
    if ((sid && sid !== sessionId) || p?.type !== "error") return;
    consoleErrors.push((p.args || []).map((a) => a?.value ?? a?.description ?? "").join(" "));
  });

  await client.send("Page.enable");
  await client.send("Runtime.enable");
  await client.send("Emulation.setDeviceMetricsOverride", {
    width: vp.width,
    height: vp.height,
    deviceScaleFactor: 2,
    mobile: vp.mobile,
  });
  await client.send("Page.addScriptToEvaluateOnNewDocument", { source: CLS_INIT });

  const evalJs = async (expression) => {
    const r = await client.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    if (r?.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r?.result?.value;
  };

  const realClickSelector = async (selector) => {
    const pt = await evalJs(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return null;
      const r = el.getBoundingClientRect();
      if (r.width < 2 || r.height < 2) return null;
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    })()`);
    if (!pt) return false;
    await client.send("Input.dispatchMouseEvent", { type: "mousePressed", x: pt.x, y: pt.y, button: "left", clickCount: 1 });
    await client.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: pt.x, y: pt.y, button: "left", clickCount: 1 });
    return true;
  };

  const saveShot = async (filename) => {
    if (!screenshotsDir) return;
    fs.mkdirSync(screenshotsDir, { recursive: true });
    const { data } = await client.send("Page.captureScreenshot", { format: "png", fromSurface: true });
    fs.writeFileSync(path.join(screenshotsDir, filename), Buffer.from(data, "base64"));
  };

  const close = async () => {
    try { await client.send("Target.closeTarget", { targetId }, undefined); } catch {}
    client.close();
  };

  return { client, evalJs, realClickSelector, saveShot, close, consoleErrors };
}

if (!fs.existsSync(path.join(DIST_DIR, "index.html"))) {
  console.error(`[verify-animus-web-journey] missing ${DIST_DIR}/index.html — run npm --prefix web/app run build first`);
  process.exit(1);
}

const srv = await startStaticServer();
let chrome = null;
const failures = [];
const report = [];

function check(cond, msg) {
  if (!cond) failures.push(msg);
}

try {
  chrome = await launchChrome();

  // 1. Desktop Live (1440x900) + Sidebar/Workbench/Cmd round-trip + 3x multi-click
  srv.setMode("live");
  {
    const tab = await openTab(chrome.browserWs, { width: 1440, height: 900, mobile: false });
    try {
      await tab.client.send("Page.navigate", { url: srv.url });
      await delay(1400);
      const initial = await tab.evalJs(SNAP_JS);
      await tab.saveShot("01-desktop-live-open.png");

      // Real human mouse clicks for sidebar + workbench round-trip
      await tab.realClickSelector("#sidebar-toggle-btn");
      await delay(250);
      const leftClosed = await tab.evalJs(SNAP_JS);
      await tab.realClickSelector("#workbench-toggle-btn");
      await delay(250);
      const bothClosed = await tab.evalJs(SNAP_JS);
      await tab.realClickSelector("#sidebar-toggle-btn");
      await delay(250);
      await tab.realClickSelector("#workbench-toggle-btn");
      await delay(250);
      const reopened = await tab.evalJs(SNAP_JS);

      // 3x multi-click non-interactive text
      const multi = await tab.evalJs(`(() => {
        const before = location.href;
        const h1 = document.querySelector("main h1, main p");
        if (!h1) return { tested: false };
        for (let i = 0; i < 3; i++) h1.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: i + 1 }));
        const a = document.activeElement;
        return {
          tested: true,
          editHijack: !!(a && (a.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(a.tagName))),
          routeJumped: location.href !== before,
        };
      })()`);

      report.push({ case: "animus-live-1440", initial, leftClosed, bothClosed, reopened, multi, consoleErrors: tab.consoleErrors.length });
      check(initial.cls < 0.05, `animus-live-1440 initial CLS ${initial.cls} >= 0.05`);
      check(reopened.cls < 0.05, `animus-live-1440 roundtrip CLS ${reopened.cls} >= 0.05`);
      check(leftClosed.overlapsCount === 0 && leftClosed.oobCount === 0, `animus-live-1440 leftClosed overlaps=${leftClosed.overlapsCount} oob=${leftClosed.oobCount}`);
      check(bothClosed.overlapsCount === 0 && bothClosed.oobCount === 0, `animus-live-1440 bothClosed overlaps=${bothClosed.overlapsCount} oob=${bothClosed.oobCount}`);
      check(reopened.overflowX <= 0, `animus-live-1440 overflowX=${reopened.overflowX}`);
      check(!initial.demoActive, "animus-live-1440 must not activate demo mode implicitly");
      check(initial.badLabelsCount === 0, `animus-live-1440 badLabels=${JSON.stringify(initial.badLabels)}`);
      check(multi.tested && !multi.editHijack && !multi.routeJumped, `animus-live-1440 multiClick failed: ${JSON.stringify(multi)}`);
      check(tab.consoleErrors.length === 0, `animus-live-1440 consoleErrors=${tab.consoleErrors.length}`);
    } finally {
      await tab.close();
    }
  }

  // 2. Desktop Demo (?demo=1, 1440x900) + Sidebar collapse screenshot
  {
    const tab = await openTab(chrome.browserWs, { width: 1440, height: 900, mobile: false });
    try {
      await tab.client.send("Page.navigate", { url: `${srv.url}/?demo=1` });
      await delay(1400);
      const initial = await tab.evalJs(SNAP_JS);
      await tab.realClickSelector("#sidebar-toggle-btn");
      await delay(250);
      const collapsed = await tab.evalJs(SNAP_JS);
      await tab.saveShot("02-desktop-demo-sidebar-collapsed.png");
      await tab.realClickSelector("#sidebar-toggle-btn");
      await delay(250);
      const reopened = await tab.evalJs(SNAP_JS);

      report.push({ case: "animus-demo-1440", initial, collapsed, reopened, consoleErrors: tab.consoleErrors.length });
      check(initial.cls < 0.05, `animus-demo-1440 initial CLS ${initial.cls} >= 0.05`);
      check(reopened.cls < 0.05, `animus-demo-1440 roundtrip CLS ${reopened.cls} >= 0.05`);
      check(collapsed.overlapsCount === 0 && collapsed.oobCount === 0, `animus-demo-1440 collapsed overlaps=${collapsed.overlapsCount} oob=${collapsed.oobCount}`);
      check(tab.consoleErrors.length === 0, `animus-demo-1440 consoleErrors=${tab.consoleErrors.length}`);
    } finally {
      await tab.close();
    }
  }

  // 3. Desktop Offline 503 (Anti-Rot Gate #6: spinners=0, floating banner CLS < 0.05)
  srv.setMode("offline");
  {
    const tab = await openTab(chrome.browserWs, { width: 1440, height: 900, mobile: false });
    try {
      await tab.client.send("Page.navigate", { url: srv.url });
      await delay(2200);
      const snap = await tab.evalJs(SNAP_JS);
      await tab.saveShot("03-desktop-offline-503-banner.png");

      report.push({ case: "animus-offline-503-1440", snap, consoleErrors: tab.consoleErrors.length });
      check(snap.cls < 0.05, `animus-offline-503 CLS ${snap.cls} >= 0.05`);
      check(snap.spinners === 0, `animus-offline-503 spinners=${snap.spinners} > 0`);
      check(snap.bannerVisible && /503/.test(snap.bannerText), `animus-offline-503 banner missing: ${snap.bannerText}`);
      check(tab.consoleErrors.length === 0, `animus-offline-503 consoleErrors=${tab.consoleErrors.length}`);
    } finally {
      await tab.close();
    }
  }

  // 4. Mobile 390x844 (Anti-Rot Gate #5: effective content area, zero overflow, CLS < 0.05)
  srv.setMode("live");
  {
    const tab = await openTab(chrome.browserWs, { width: 390, height: 844, mobile: true });
    try {
      await tab.client.send("Page.navigate", { url: `${srv.url}/?demo=1` });
      await delay(1400);
      const snap = await tab.evalJs(SNAP_JS);
      await tab.saveShot("04-mobile-390-demo.png");

      report.push({ case: "animus-demo-390", snap, consoleErrors: tab.consoleErrors.length });
      check(snap.cls < 0.05, `animus-demo-390 CLS ${snap.cls} >= 0.05`);
      check(snap.overflowX <= 0, `animus-demo-390 overflowX=${snap.overflowX}`);
      check(snap.mainRatio >= 0.95 && snap.maxAsideWidth === 0, `animus-demo-390 mainRatio=${snap.mainRatio} maxAsideWidth=${snap.maxAsideWidth}`);
      check(snap.overlapsCount === 0 && snap.oobCount === 0, `animus-demo-390 overlaps=${snap.overlapsCount} oob=${snap.oobCount}`);
      check(tab.consoleErrors.length === 0, `animus-demo-390 consoleErrors=${tab.consoleErrors.length}`);
    } finally {
      await tab.close();
    }
  }

  // 5. Desktop Empty Workspace (1440x900, harnesses: [] -> zero undefined/sess-undefined labels)
  srv.setMode("empty");
  {
    const tab = await openTab(chrome.browserWs, { width: 1440, height: 900, mobile: false });
    try {
      await tab.client.send("Page.navigate", { url: srv.url });
      await delay(1400);
      const snap = await tab.evalJs(SNAP_JS);
      await tab.saveShot("05-desktop-empty-workspace.png");

      report.push({ case: "animus-empty-1440", snap, consoleErrors: tab.consoleErrors.length });
      check(snap.cls < 0.05, `animus-empty-1440 CLS ${snap.cls} >= 0.05`);
      check(snap.overflowX <= 0, `animus-empty-1440 overflowX=${snap.overflowX}`);
      check(snap.overlapsCount === 0 && snap.oobCount === 0, `animus-empty-1440 overlaps=${snap.overlapsCount} oob=${snap.oobCount}`);
      check(snap.badLabelsCount === 0, `animus-empty-1440 badLabels=${JSON.stringify(snap.badLabels)}`);
      check(!snap.demoActive, "animus-empty-1440 must not activate demo mode implicitly");
      check(tab.consoleErrors.length === 0, `animus-empty-1440 consoleErrors=${tab.consoleErrors.length}`);
    } finally {
      await tab.close();
    }
  }

  // 6. Mobile Empty Workspace (390x844, harnesses: [] -> zero undefined/sess-undefined labels)
  {
    const tab = await openTab(chrome.browserWs, { width: 390, height: 844, mobile: true });
    try {
      await tab.client.send("Page.navigate", { url: srv.url });
      await delay(1400);
      const snap = await tab.evalJs(SNAP_JS);
      await tab.saveShot("06-mobile-390-empty-workspace.png");

      report.push({ case: "animus-empty-390", snap, consoleErrors: tab.consoleErrors.length });
      check(snap.cls < 0.05, `animus-empty-390 CLS ${snap.cls} >= 0.05`);
      check(snap.overflowX <= 0, `animus-empty-390 overflowX=${snap.overflowX}`);
      check(snap.mainRatio >= 0.95 && snap.maxAsideWidth === 0, `animus-empty-390 mainRatio=${snap.mainRatio} maxAsideWidth=${snap.maxAsideWidth}`);
      check(snap.overlapsCount === 0 && snap.oobCount === 0, `animus-empty-390 overlaps=${snap.overlapsCount} oob=${snap.oobCount}`);
      check(snap.badLabelsCount === 0, `animus-empty-390 badLabels=${JSON.stringify(snap.badLabels)}`);
      check(tab.consoleErrors.length === 0, `animus-empty-390 consoleErrors=${tab.consoleErrors.length}`);
    } finally {
      await tab.close();
    }
  }

  console.log(JSON.stringify({ ok: failures.length === 0, failures, report }, null, 2));
} finally {
  await closeChrome(chrome);
  srv.server.close();
}

process.exit(failures.length === 0 ? 0 : 1);
