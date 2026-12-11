import { state } from "./store.js";
export const A2A_CLIENT_CONSTANTS = Object.freeze({ WIRE_VERSION: "1.0", MEDIA_TYPE: "application/a2a+json", EXT_GENUI_V1: "https://animus.wiki/extensions/genui/v1", EXT_GUARDED_APPROVAL_V1: "https://animus.wiki/extensions/guarded-approval/v1", MEDIA_TYPE_CARD: "application/vnd.animus.card+json", MEDIA_TYPE_UI_TEMPLATE: "application/vnd.animus.ui-template+json", MEDIA_TYPE_HTML_WIDGET_REF: "application/vnd.animus.html-widget-ref+json" });
const H = Object.freeze({ "content-type": "application/json" });
const LOCAL_TOKEN_KEY = "animus.localAuthToken";
const enc = encodeURIComponent, V1 = "/api/v1", isArr = Array.isArray;
export function getLocalAuthToken() {
  try { return typeof sessionStorage !== "undefined" ? String(sessionStorage.getItem(LOCAL_TOKEN_KEY) || "").trim() : ""; } catch { return ""; }
}
export function setLocalAuthToken(token) {
  try {
    if (typeof sessionStorage === "undefined") return;
    const clean = String(token || "").trim();
    if (clean) sessionStorage.setItem(LOCAL_TOKEN_KEY, clean);
    else sessionStorage.removeItem(LOCAL_TOKEN_KEY);
  } catch {}
}
export function buildPeerPairCommand(channel, peerId = "", origin = typeof location !== "undefined" ? location.origin : "http://127.0.0.1:17421") {
  const ch = channel === "stable" ? "stable" : "dev";
  const peer = String(peerId || "").trim();
  const endpoint = String(origin || "http://127.0.0.1:17421").replace(/\/+$/, "");
  return `animus peer pair --endpoint ${endpoint} --channel ${ch}${peer ? ` --peer ${peer}` : ""}`;
}
const withAuth = (init = {}) => {
  const tok = getLocalAuthToken();
  if (!tok) return init;
  const headers = new Headers(init.headers || undefined);
  if (!headers.has("authorization")) headers.set("Authorization", `Bearer ${tok}`);
  return { ...init, headers };
};
const apiFetch = (url, init = {}) => fetch(url, withAuth(init));
const jInit = (m, b) => (b === undefined ? { method: m } : { method: m, headers: H, body: JSON.stringify(b) });
const errText = (d, fb) => d.detail || d.error?.message || (typeof d.error === "string" ? d.error : "") || fb;
const safe = async (fn, fb) => { try { return await fn(); } catch (e) { return typeof fb === "function" ? fb(e) : fb; } };
const getJson = (u) => safe(async () => { const r = await apiFetch(u); return r.ok ? r.json().catch(() => null) : null; }, null);
export const LONG_TASK_TIMEOUT_MS = 300_000;
export async function fetchWithTimeout(url, init = {}, ms = LONG_TASK_TIMEOUT_MS) {
  const ext = init.signal;
  if (typeof AbortController === "undefined") return apiFetch(url, init);
  const c = new AbortController();
  let to = false;
  const t = ms > 0 ? setTimeout(() => { to = true; c.abort(); }, ms) : null;
  const ab = () => c.abort();
  if (ext) ext.aborted ? ab() : ext.addEventListener("abort", ab, { once: true });
  try { return await apiFetch(url, { ...init, signal: c.signal }); }
  catch (e) { if (to) { const x = new Error(`Request timed out after ${Math.round(ms / 1000)}s`); x.name = "TimeoutError"; throw x; } throw e; }
  finally { if (t !== null) clearTimeout(t); if (ext) ext.removeEventListener("abort", ab); }
}
async function reqJson(method, url, p, o = null, fallbackData = {}) {
  const init = { ...jInit(method, p), ...(o?.signal ? { signal: o.signal } : {}) };
  const r = o ? await fetchWithTimeout(url, init, o.timeoutMs ?? LONG_TASK_TIMEOUT_MS) : await apiFetch(url, init);
  return { ok: r.ok, status: r.status, data: await r.json().catch(() => fallbackData) };
}
const postJson = (url, p = {}, o = null) => reqJson("POST", url, p, o);
export const postLocalAuthSession = () => safe(() => postJson(`${V1}/auth/session`, {}), { ok: false, status: 0, data: {} });
export const fetchPreferences = () => getJson(`${V1}/preferences`);
export const patchPreferences = (p) => safe(async () => { const r = await reqJson("PATCH", `${V1}/preferences`, p, null, null); return r.ok ? r.data : null; }, null);
export async function fetchFleetAndAcl() {
  const [h, a] = await Promise.all([apiFetch(`${V1}/harnesses`), apiFetch(`${V1}/acl`)]);
  if (!h.ok) return { ok: false, status: h.status, error: errText(await h.json().catch(() => ({})), h.statusText || "Failed to load fleet") };
  return { ok: true, harnesses: (await h.json()).harnesses || [], aclRules: a.ok ? (await a.json()).rules || [] : [] };
}
export const fetchMeshHosts = () => safe(async () => {
  const r = await apiFetch(`${V1}/mesh/hosts`), d = await r.json().catch(() => ({}));
  return r.ok ? { ok: true, status: r.status, hosts: isArr(d.hosts) ? d.hosts : [] } : { ok: false, status: r.status, hosts: [], error: errText(d, r.statusText || "Failed to load hosts") };
}, (e) => ({ ok: false, status: 0, hosts: [], error: e instanceof Error ? e.message : "" }));
export const fetchSessions = async () => { const d = await getJson(`${V1}/sessions`); return d ? { ok: true, status: 200, sessions: isArr(d.sessions) ? d.sessions : [] } : { ok: false, status: 0, sessions: [] }; };
export const createRemoteSession = (p = {}) => safe(() => postJson(`${V1}/sessions`, p), (e) => ({ ok: false, status: 0, data: { detail: e instanceof Error ? e.message : "" } }));
export const deleteRemoteSession = (id) => safe(() => reqJson("DELETE", `${V1}/sessions/${enc(id)}`), { ok: false, status: 0, data: {} });
export const postSessionPrompt = (id, p, o = {}) => postJson(`${V1}/sessions/${enc(id)}/prompt`, p, o);
export const postSessionCancel = (id) => safe(() => postJson(`${V1}/sessions/${enc(id)}/cancel`, {}), { ok: false, status: 0, data: {} });
export const postSessionRollover = (id, p = {}) => postJson(`${V1}/sessions/${enc(id)}/rollover`, p);
export async function fetchWorkspaceChanges(id) {
  const d = await getJson(`${V1}/workspace/changes${id ? `?sessionId=${enc(id)}` : ""}`);
  if (!d || typeof d !== "object") return null;
  const raw = isArr(d.files) ? d.files : isArr(d.changes) ? d.changes : isArr(d.modifiedFiles) ? d.modifiedFiles : [];
  return {
    branch: d.branch || d.head || "",
    clean: Boolean(d.clean ?? !raw.length),
    files: raw.map((f) => ({ path: String(f.path || f.file || ""), status: String(f.status || f.kind || "M").toUpperCase().slice(0, 2), additions: Number(f.additions ?? f.added ?? 0), deletions: Number(f.deletions ?? f.removed ?? 0), diff: f.diff || f.patch || "", expanded: false })),
  };
}
export const fetchDaemonApprovals = async () => { const d = await getJson(`${V1}/approvals`); return d && isArr(d.approvals) ? d.approvals : null; };
export const postDaemonApprovalDecision = (id, decision, reason, diffSha256) => postJson(`${V1}/approvals/${enc(id)}/decide`, { decision, reason: reason || undefined, diffSha256: diffSha256 || "" });
export const fetchHarnessApprovals = async (h) => { const d = await getJson(`${V1}/harnesses/${enc(h)}/approvals`); return d ? d.approvals || [] : null; };
export const postApprovalDecision = (h, id, decision, reason) => postJson(`${V1}/harnesses/${enc(h)}/approvals/${enc(id)}/decide`, { decision, reason: reason || undefined });
export const postOpsControl = (h, p) => apiFetch(`${V1}/harnesses/${enc(h)}/ops`, jInit("POST", p));
export const postA2aStreamingMessage = (h, text) => apiFetch(`/a2a/${enc(h)}/message:stream`, {
  method: "POST",
  headers: { "content-type": A2A_CLIENT_CONSTANTS.MEDIA_TYPE, "A2A-Version": A2A_CLIENT_CONSTANTS.WIRE_VERSION, "A2A-Extensions": `${A2A_CLIENT_CONSTANTS.EXT_GENUI_V1},${A2A_CLIENT_CONSTANTS.EXT_GUARDED_APPROVAL_V1}` },
  body: JSON.stringify({ tenant: h, message: { messageId: crypto.randomUUID(), role: "ROLE_USER", parts: [{ text, mediaType: "text/plain" }] } }),
});
export const postA2aFederate = (sourceHarnessId, targetHarnessId, prompt) => apiFetch(`${V1}/a2a/federate`, jInit("POST", { sourceHarnessId, targetHarnessId, prompt }));
const ep = (d, h) => (state.apiMode === "daemon" ? d : h);
export const fetchHostAgents = async (h) => { const d = await getJson(ep(`${V1}/mesh/hosts/${enc(h)}/agents`, `/api/hosts/${enc(h)}/agents`)); return d && isArr(d.agents) ? d.agents : null; };
export const postMeshDispatch = (p, o = {}) => postJson(ep(`${V1}/mesh/dispatch`, "/api/mesh/dispatch"), p, o);
export const postMeshSessionAction = (h, id, a, p = {}, o = {}) => postJson(ep(`${V1}/mesh/sessions/${enc(h)}/${enc(id)}/${enc(a)}`, `/api/mesh/sessions/${enc(h)}/${enc(id)}/${enc(a)}`), p, o);
export const postMeshHotReload = (h, p = {}) => postJson(ep(`${V1}/hot-reload`, `/api/mesh/hosts/${enc(h)}/hot-reload`), p);
export const fetchNoemaTopology = () => reqJson("GET", ep(`${V1}/noema/topology`, "/api/noema/topology"), undefined, null, null);
export const postNoemaSpawn = (p = {}) => postJson(ep(`${V1}/noema/loci/spawn`, "/api/noema/loci/spawn"), p);
export const postNoemaPromote = (id, p = {}) => postJson(ep(`${V1}/noema/loci/${enc(id)}/promote`, `/api/noema/loci/${enc(id)}/promote`), p);
export const postNoemaRetire = (id, p = {}) => postJson(ep(`${V1}/noema/loci/${enc(id)}/retire`, `/api/noema/loci/${enc(id)}/retire`), p);
export const postNoemaMitosis = (p = {}) => postJson(ep(`${V1}/noema/mitosis`, "/api/noema/mitosis"), p);
export const fetchCockpitProjection = () => getJson(`${V1}/cockpit`);
export const postCockpitFriction = (p = {}) => postJson(`${V1}/cockpit/friction`, p);
export const postCockpitSweep = () => postJson(`${V1}/cockpit/sweep`, {});
export function openDaemonEventsSse(cb = {}) {
  if (typeof EventSource === "undefined") return null;
  let closed = false;
  const es = new EventSource(`${V1}/events`), on = (e, fn) => es.addEventListener(e, fn);
  on("open", () => { if (!closed) cb.onOpen?.(); });
  on("message", (ev) => { if (!closed && ev.data && ev.data !== "keepalive") try { cb.onEvent?.(JSON.parse(ev.data)); } catch {} });
  on("resync_required", (ev) => { if (!closed) { let p = {}; if (ev?.data) try { p = JSON.parse(ev.data); } catch {} cb.onResync?.(p); } });
  on("error", () => { if (!closed) cb.onError?.(); });
  return { close() { closed = true; es.close(); } };
}
export async function consumeSseResponse(res, onFrame, onRawJson) {
  const rd = res.body?.getReader();
  if (!rd) return;
  const dec = new TextDecoder();
  let buf = "", i;
  for (;;) {
    const { done, value } = await rd.read();
    if (done) break;
    buf += dec.decode(value, { stream: true });
    while ((i = buf.indexOf("\n\n")) !== -1) {
      const ls = buf.slice(0, i).split("\n").filter((l) => l.startsWith("data:")).map((l) => l.slice(5).trim());
      buf = buf.slice(i + 2);
      if (!ls.length) continue;
      const s = ls.join("\n");
      onRawJson?.(s);
      try { const f = JSON.parse(s); onFrame?.(f.result || f); } catch {}
    }
  }
}
export async function openHarnessWebSocket(hId, cb = {}) {
  let ws;
  try {
    const r = await apiFetch(`${V1}/ws-ticket`, jInit("POST", { targetScope: `harness:${hId}` }));
    if (!r.ok) { cb.onAuthError?.(); return null; }
    const { ticket } = await r.json();
    if (!ticket || typeof WebSocket === "undefined") throw new Error("WebSocket unavailable");
    const proto = typeof location !== "undefined" && location.protocol === "https:" ? "wss:" : "ws:";
    ws = new WebSocket(`${proto}//${typeof location !== "undefined" ? location.host : "localhost"}${V1}/harnesses/${enc(hId)}/ws`, ["animus-v1", `animus-ticket.${ticket}`]);
  } catch (err) { cb.onError?.(err); return null; }
  let closed = false;
  const ping = setInterval(() => { if (!closed && ws.readyState === WebSocket.OPEN) ws.send("ping"); }, 25_000);
  const done = () => { closed = true; clearInterval(ping); };
  const on = (e, fn) => ws.addEventListener(e, fn);
  on("open", () => { if (!closed) cb.onOpen?.(hId); });
  on("error", (ev) => { if (!closed) cb.onError?.(ev); });
  on("close", () => { const a = !closed; done(); if (a) cb.onClose?.(hId); });
  on("message", (ev) => { if (!closed && ev.data !== "pong") try { cb.onFrame?.(hId, JSON.parse(ev.data)); } catch {} });
  return { harnessId: hId, close() { done(); if (ws.readyState < 2) ws.close(); } };
}
