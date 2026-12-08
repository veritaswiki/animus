import * as api from "../api.js";
import { getLocale, t } from "../i18n/index.js";
import { $, cleanLabel, createEmptyContextMeter, getActiveSession, state, syncActiveSessionSnapshot, upsertMessage } from "../store.js";
import { appendSseLog, clearChatStream, decodeStreamResponsePayload, rebuildChatForLocale, renderChatStream } from "../views/chat.js";
import { hideAppBanner, showAppBanner } from "../views/feedback.js";
import { getSelectedAgentDescriptor } from "../views/mesh.js";
import { setConnStatus } from "../views/sidebar.js";
import { setComposerMode, updateDemoButtons, updateTopbarContext } from "./layout.js";
const isArr = Array.isArray;
function normalizeApprovalRecord(r) {
if (!r || typeof r !== "object") return null;
const approvalId = r.approvalId || r.approval_id || r.id || "";
if (!approvalId) return null;
return { approvalId, action: r.action || "guarded_action", status: String(r.status || "pending").toLowerCase(), channel: r.channel || "dev", diffSha256: r.diffSha256 || r.diff_sha256 || "", challenge: r.challenge || { summary: r.summary || r.action || "", diffPreview: r.diffPreview || r.diff_preview || r.diff || r.command || "" } };
}
function normalizeMeter(r, base = createEmptyContextMeter()) {
const out = { ...base };
if (!r || typeof r !== "object") return out;
for (const k of Object.keys(out)) {
const v = r[k] ?? r[k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`)];
if (v !== undefined) out[k] = typeof out[k] === "boolean" ? Boolean(v) : Number(v) || 0;
}
return out;
}
const makeSession = (o) => ({ title: t("sidebar.newSession"), hostId: "local", channel: "dev", branch: "main", status: "ok", updatedAt: Date.now(), messages: [], touchedFiles: [], memoryItems: [], contextMeter: createEmptyContextMeter(), ...o });
export function normalizeAgentDescriptor(r, hostId = "") {
if (!r || typeof r !== "object") return null;
const provider = cleanLabel(r.provider || r.id || r.name) || "antigravity";
return { ...r, agentId: cleanLabel(r.agentId || r.agent_id || r.id) || (hostId ? `${hostId}:${provider}` : provider), provider };
}
export function normalizeHarnessRecord(r) {
if (!r || typeof r !== "object") return null;
const rawDisplay = cleanLabel(r.displayName || r.display_name || r.hostname || r.name);
const harnessId = cleanLabel(r.harnessId || r.harness_id || r.hostId || r.host_id || r.id) || rawDisplay;
if (!harnessId) return null;
const agents = isArr(r.agents) ? r.agents.map((a) => normalizeAgentDescriptor(a, harnessId)).filter(Boolean) : [];
return { ...r, harnessId, displayName: rawDisplay || harnessId, channel: cleanLabel(r.channel) || "dev", status: cleanLabel(r.status) || (r.online === true ? "online" : "offline"), agents, lastSeenAt: r.lastSeenAt || r.last_seen_at || Date.now() };
}
export function buildHubSessionForHarness(h) {
const hostId = cleanLabel(h?.harnessId) || "local", channel = cleanLabel(h?.channel) || "dev";
return makeSession({ id: `sess-${hostId}`, title: cleanLabel(h?.displayName || h?.harnessId) || t("sidebar.newSession"), autoTitlePending: true, hostId, channel, branch: channel, status: h?.status === "online" ? "ok" : "offline", updatedAt: h?.lastSeenAt || Date.now() });
}
function normalizeDaemonSession(r, hostId, channel) {
const id = cleanLabel(r.sessionId || r.session_id || r.id) || `sess-${Date.now().toString(36)}`;
const safeHostId = cleanLabel(hostId) || "local";
const messages = (isArr(r.messages) ? r.messages : []).map((m, idx) => ({
id: m.id || `${id}:msg-${idx}`,
role: m.role === "user" || m.role === "ROLE_USER" ? "ROLE_USER" : "ROLE_AGENT",
authorLabel: m.role === "user" ? t("chat.operator") : cleanLabel(r.provider) || safeHostId,
text: m.text || "",
ts: m.timestamp ? Date.parse(m.timestamp) || Date.now() : Date.now(),
}));
const tsRaw = r.updatedAt || r.updated_at;
return makeSession({ id, title: cleanLabel(r.title) || (messages[0]?.text ? messages[0].text.slice(0, 44) : t("sidebar.newSession")), hostId: safeHostId, channel: cleanLabel(r.channel) || cleanLabel(channel) || "dev", branch: cleanLabel(r.branch) || "main", remotePersisted: true, updatedAt: tsRaw ? Date.parse(tsRaw) || Date.now() : Date.now(), messages, contextMeter: normalizeMeter(r.meter || r.contextMeter || r.context_meter) });
}
export function createFleetRuntime({ appendMessage, handleGenUiAction, pacedStreamFlush, getStickyScroll, refreshSidebar, refreshComposer, refreshWorkbench, getNoemaActions }) {
let cachedDemoTier2 = null, wsTimer = null, wsTries = 0, wsGen = 0;
const getCachedDemoTier2 = () => cachedDemoTier2;
const cancelWs = () => { if (wsTimer !== null) { clearTimeout(wsTimer); wsTimer = null; } wsTries = 0; wsGen += 1; };
const closeStreams = () => { state.sessionWsHandle?.close(); state.daemonEventsHandle?.close(); state.sessionWsHandle = state.daemonEventsHandle = null; };
const pushMsg = (f, author = state.selectedHarnessId || t("chat.assistant")) => appendMessage({ role: "ROLE_AGENT", authorLabel: author, ts: Date.now(), ...f });
const errOf = (d, st) => d?.detail || d?.error?.message || d?.error || t("banner.actionFailed", { status: st });
const pushErr = (d, author) => pushMsg({ state: "TASK_STATE_FAILED", errorDetail: String(d) }, author);
const syncAgents = (list) => { state.hostAgents = {}; for (const h of list) if (isArr(h.agents)) state.hostAgents[h.harnessId] = h.agents; };
const syncUi = (c) => { refreshSidebar(); if (c) refreshComposer(); refreshWorkbench(); renderChatStream(handleGenUiAction); };
const setAct = (x) => { state.activeSessionId = x.id; state.messages = x.messages; state.contextMeter = { ...x.contextMeter }; syncUi(); };
function scheduleWs(id, gen) {
if (gen !== wsGen || wsTimer !== null || state.demoMode || state.apiMode !== "hub" || state.selectedHarnessId !== id || wsTries >= 5) return;
wsTimer = setTimeout(() => {
wsTimer = null;
if (gen === wsGen && !state.demoMode && state.apiMode === "hub" && state.selectedHarnessId === id) void connectHarnessWebSocket(true);
}, Math.min(1000 * (2 ** wsTries++), 30000));
}
function syncInlineApprovalsWithState() {
const byId = new Map((state.approvals || []).map((a) => [a.approvalId, a]));
let touched = false;
for (const msg of state.messages) {
if (!isArr(msg.inlineApprovals)) continue;
for (let i = 0; i < msg.inlineApprovals.length; i += 1) {
const latest = byId.get(msg.inlineApprovals[i].approvalId);
if (latest && latest.status !== msg.inlineApprovals[i].status) { msg.inlineApprovals[i] = { ...msg.inlineApprovals[i], ...latest }; touched = true; }
}
}
const pendingList = (state.approvals || []).filter((a) => a.status === "pending");
if (pendingList.length && state.activeRun) {
const activeTurn = state.messages.find((m) => m.id === `turn:${state.activeRun.turnId}`);
if (activeTurn) {
const list = isArr(activeTurn.inlineApprovals) ? [...activeTurn.inlineApprovals] : [];
for (const p of pendingList) if (!list.some((x) => x.approvalId === p.approvalId)) { list.push(p); touched = true; }
if (touched) { activeTurn.inlineApprovals = list; activeTurn.phase = "approval"; state.activeRun.phase = "approval"; }
}
}
if (touched) pacedStreamFlush.schedule();
}
function handleStreamPayload(harnessId, payload) {
decodeStreamResponsePayload(harnessId, payload, {
onAppend: (entry) => { upsertMessage(entry); pacedStreamFlush.schedule(); },
onApprovalNeeded: (obj) => {
const norm = obj?.approvalId ? normalizeApprovalRecord(obj) : null;
if (norm) {
const i = state.approvals.findIndex((a) => a.approvalId === norm.approvalId);
i >= 0 ? (state.approvals[i] = { ...state.approvals[i], ...norm }) : state.approvals.unshift(norm);
refreshWorkbench();
}
if (state.selectedHarnessId && !state.demoMode) void refreshApprovals(state.selectedHarnessId);
},
onMeterUpdated: (m) => { state.contextMeter = normalizeMeter(m, state.contextMeter); refreshWorkbench(); },
});
}
async function refreshWorkspaceChanges(sessionId = state.activeSessionId) {
if (state.demoMode) return;
const ch = await api.fetchWorkspaceChanges(sessionId);
if (!ch) return;
state.workspaceChanges = ch;
const active = getActiveSession();
if (active && ch.branch) active.branch = ch.branch;
state.touchedFiles = ch.files;
if (active) active.touchedFiles = ch.files;
refreshWorkbench();
refreshSidebar();
}
async function refreshApprovals(harnessId = state.selectedHarnessId) {
try {
const list = state.apiMode === "daemon" ? await api.fetchDaemonApprovals() : harnessId ? await api.fetchHarnessApprovals(harnessId) : null;
if (isArr(list)) { state.approvals = list.map(normalizeApprovalRecord).filter(Boolean); syncInlineApprovalsWithState(); refreshWorkbench(); }
} catch {}
}
async function refreshHostAgents(harnessId) {
if (!harnessId || state.demoMode) return;
try {
if (state.apiMode === "daemon") {
const res = await api.fetchMeshHosts();
if (res.ok) { for (const h of res.hosts) if (isArr(h.agents)) state.hostAgents[h.hostId] = h.agents; refreshComposer(); refreshWorkbench(); }
return;
}
const agents = await api.fetchHostAgents(harnessId);
if (agents) { state.hostAgents[harnessId] = agents; refreshComposer(); refreshWorkbench(); }
} catch {}
}
async function selectHarness(harnessId, explicitAgent = null) {
if (state.selectedHarnessId !== harnessId) cancelWs();
state.selectedHarnessId = harnessId;
const sel = explicitAgent || getSelectedAgentDescriptor();
state.selectedAgentId = sel?.agentId || null;
state.selectedProvider = sel?.provider || "antigravity";
updateTopbarContext();
refreshComposer();
refreshWorkbench();
if (!state.demoMode && harnessId) await Promise.all([refreshApprovals(harnessId), refreshHostAgents(harnessId), refreshWorkspaceChanges(state.activeSessionId)]);
}
function applyLocalApprovalStatus(id, decision) {
const next = decision === "approve" ? "approved" : "rejected";
const target = state.approvals.find((a) => a.approvalId === id);
if (target) target.status = next;
for (const msg of state.messages) for (const a of msg.inlineApprovals || []) if (a.approvalId === id) a.status = next;
if (state.activeRun?.phase === "approval") state.activeRun.phase = decision === "approve" ? "tool" : "generating";
pacedStreamFlush.schedule();
refreshWorkbench();
}
async function decideApproval(id, decision, reason = "") {
if (state.demoMode) {
applyLocalApprovalStatus(id, decision);
pushMsg({ state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED", text: t("demo.approvalRecorded", { decision: t(decision === "approve" ? "approvals.statusApproved" : "approvals.statusRejected"), id }) });
return;
}
const existing = state.approvals.find((a) => a.approvalId === id);
const { ok, status, data } = state.apiMode === "daemon"
? await api.postDaemonApprovalDecision(id, decision, reason, existing?.diffSha256 || "")
: state.selectedHarnessId ? await api.postApprovalDecision(state.selectedHarnessId, id, decision, reason) : { ok: false, status: 400, data: { error: "No host selected" } };
if (!ok) { pushErr(errOf(data, status)); return; }
applyLocalApprovalStatus(id, decision);
await refreshApprovals(state.selectedHarnessId);
}
async function triggerOpsControl(h, op) {
let releaseTag;
if (op === "ops.deploy" && h.channel === "stable") {
releaseTag = window.prompt("Signed SemVer release tag (e.g. v0.3.0):", "v0.3.0");
if (!releaseTag) return;
}
if (state.demoMode) { pushMsg({ state: "TASK_STATE_COMPLETED", text: t("demo.opsDispatched", { op, host: h.harnessId }) }, h.harnessId); return; }
const res = await api.postOpsControl(h.harnessId, { op, releaseTag });
if (!res.ok) { pushErr(errOf(await res.json().catch(() => ({})), res.status), h.harnessId); return; }
await api.consumeSseResponse(res, (f) => handleStreamPayload(h.harnessId, f));
}
function connectDaemonSse() {
state.daemonEventsHandle?.close();
state.daemonEventsHandle = null;
if (state.demoMode || state.apiMode !== "daemon") return;
state.daemonEventsHandle = api.openDaemonEventsSse({
onOpen: () => setConnStatus("conn.live", true),
onEvent: (f) => handleStreamPayload(state.selectedHarnessId || "local", f),
onError: () => setConnStatus("conn.wsClosed", false),
onResync: async () => {
const p = state.harnesses[0];
const [sr] = await Promise.all([api.fetchSessions(), refreshApprovals(state.selectedHarnessId), refreshWorkspaceChanges(state.activeSessionId)]);
if (sr?.ok && sr.sessions.length) {
state.sessions = sr.sessions.map((s) => normalizeDaemonSession(s, p?.harnessId || state.selectedHarnessId || "local", p?.channel || "dev"));
const cur = state.sessions.find((s) => s.id === state.activeSessionId) || state.sessions[0];
if (cur) { state.activeSessionId = cur.id; state.messages = cur.messages; state.contextMeter = { ...cur.contextMeter }; }
syncUi();
}
},
});
}
async function connectHarnessWebSocket(reconnecting = false) {
if (!reconnecting) cancelWs();
if (state.demoMode || !state.selectedHarnessId) return;
if (state.apiMode === "daemon") { connectDaemonSse(); return; }
state.sessionWsHandle?.close();
state.sessionWsHandle = null;
const hId = state.selectedHarnessId, gen = wsGen;
let authErr = false;
const handle = await api.openHarnessWebSocket(hId, {
onAuthError: () => { authErr = true; cancelWs(); setConnStatus("conn.authRequired", false); },
onError: () => { if (gen === wsGen) setConnStatus("conn.wsClosed", false); },
onOpen: (id) => { if (gen === wsGen) { wsTries = 0; if (wsTimer !== null) { clearTimeout(wsTimer); wsTimer = null; } setConnStatus("conn.wsLive", true, { host: id }); } },
onClose: (id) => { if (gen === wsGen) { setConnStatus("conn.wsClosed", false); scheduleWs(id || hId, gen); } },
onFrame: (id, f) => {
if (state.selectedHarnessId !== id) return;
if (f.type === "session.snapshot") {
if (isArr(f.agents)) state.hostAgents[id] = f.agents;
state.approvals = (f.pendingApprovals || []).map(normalizeApprovalRecord).filter(Boolean);
syncInlineApprovalsWithState();
refreshComposer();
refreshWorkbench();
} else if (f.type === "presence.update" || f.type === "card.update") {
if (isArr(f.agents)) { state.hostAgents[id] = f.agents; refreshComposer(); refreshWorkbench(); }
} else if (f.type === "a2a.stream_event") handleStreamPayload(id, f.payload);
else if (f.type === "approval.requested") void refreshApprovals(id);
else if (f.type === "noema.topology" || f.type === "noema.control_applied" || f.type === "noema.envelope_relayed") void getNoemaActions()?.then?.((m) => m.refreshNoemaTopology());
},
});
if (gen !== wsGen) { handle?.close(); return; }
state.sessionWsHandle = handle;
if (!handle && !authErr) scheduleWs(hId, gen);
}
function resetLiveState() {
cancelWs();
closeStreams();
Object.assign(state, {
harnesses: [], hostAgents: {}, sessions: [], selectedHarnessId: null, selectedAgentId: null, selectedProvider: "antigravity",
approvals: [], selfPrRuns: [], aclRules: [], touchedFiles: [], workspaceChanges: null, memoryItems: [], selectedToolStep: null,
noemaTopology: null, noemaShowAllLoci: false, noemaBusy: false, stressMode: false,
});
state.contextMeter = createEmptyContextMeter();
setComposerMode("prompt");
clearChatStream(handleGenUiAction);
refreshSidebar();
refreshComposer();
refreshWorkbench();
}
async function bootLocalDaemonMode() {
if (api.getLocalAuthToken()) {
const authRes = await api.postLocalAuthSession();
if (!authRes.ok) {
if (authRes.status === 401) api.setLocalAuthToken("");
return { ok: false, status: authRes.status, error: errOf(authRes.data, authRes.status) };
}
}
const meshRes = await api.fetchMeshHosts();
if (!meshRes.ok) {
if (meshRes.status === 401) api.setLocalAuthToken("");
return meshRes;
}
state.apiMode = "daemon";
hideAppBanner();
state.demoMode = false;
updateDemoButtons();
state.contextMeter = createEmptyContextMeter();
state.harnesses = meshRes.hosts.map(normalizeHarnessRecord).filter(Boolean);
syncAgents(state.harnesses);
const p = state.harnesses[0], sr = await api.fetchSessions();
if (sr.ok && sr.sessions.length) state.sessions = sr.sessions.map((s) => normalizeDaemonSession(s, p?.harnessId || "local", p?.channel || "dev"));
else if (p) state.sessions = [makeSession({ id: `sess-${Date.now().toString(36)}`, autoTitlePending: true, hostId: p.harnessId, channel: p.channel, remotePersisted: false })];
setConnStatus("conn.live", true);
if (state.sessions.length) { state.activeSessionId = state.sessions[0].id; state.messages = state.sessions[0].messages; }
if (p) { await selectHarness(p.harnessId); connectDaemonSse(); }
syncUi(1);
return { ok: true };
}
async function submitLocalAuthToken(token) {
api.setLocalAuthToken(token);
const authRes = await api.postLocalAuthSession();
if (!authRes.ok && authRes.status === 401) api.setLocalAuthToken("");
await loadLiveFleet();
}
async function loadLiveFleet() {
try {
const r = await api.fetchFleetAndAcl();
if (!r.ok) {
let fail = r;
if (r.status === 404) {
const daemonRes = await bootLocalDaemonMode();
if (daemonRes.ok) return;
fail = daemonRes;
}
if (fail.status === 401) api.setLocalAuthToken("");
state.demoMode = false;
updateDemoButtons();
resetLiveState();
const isAuth = fail.status === 401 || fail.status === 403;
setConnStatus(isAuth ? "conn.authRequired" : "conn.httpError", false, { status: fail.status });
showAppBanner({ severity: isAuth ? "warn" : "error", title: t(isAuth ? "banner.authTitle" : "banner.hubErrorTitle", { status: fail.status }), detail: fail.error || "", onRetry: () => void loadLiveFleet(), onOpenDemo: () => void enableDemoMode(true), ...(fail.status === 401 ? { onSubmitToken: (tok) => void submitLocalAuthToken(tok) } : {}) });
return;
}
state.apiMode = "hub";
hideAppBanner();
state.demoMode = false;
updateDemoButtons();
state.harnesses = (isArr(r.harnesses) ? r.harnesses : []).map(normalizeHarnessRecord).filter(Boolean);
syncAgents(state.harnesses);
state.contextMeter = createEmptyContextMeter();
state.sessions = state.harnesses.map(buildHubSessionForHarness);
state.aclRules = r.aclRules;
setConnStatus("conn.live", true);
if (state.harnesses.length) { state.activeSessionId = state.sessions[0].id; await selectHarness(state.harnesses[0].harnessId); }
syncUi(1);
} catch (err) {
state.demoMode = false;
updateDemoButtons();
resetLiveState();
setConnStatus("conn.networkError", false);
showAppBanner({ severity: "error", title: t("banner.netErrorTitle"), detail: err instanceof Error ? err.message : "", onRetry: () => void loadLiveFleet(), onOpenDemo: () => void enableDemoMode(true) });
}
}
function syncDemoUrlParam(on, stress) {
if (typeof history === "undefined" || typeof history.replaceState !== "function" || typeof location === "undefined") return;
try {
const u = new URL(location.href);
if (on) { u.searchParams.set("demo", "1"); stress ? u.searchParams.set("break_ui", "1") : u.searchParams.delete("break_ui"); }
else { u.searchParams.delete("demo"); u.searchParams.delete("break_ui"); }
history.replaceState(null, "", `${u.pathname}${u.search}${u.hash}`);
} catch {}
}
async function enableDemoMode(on, { stress = state.stressMode } = {}) {
cancelWs();
state.demoMode = on;
state.stressMode = on ? Boolean(stress) : false;
syncDemoUrlParam(state.demoMode, state.stressMode);
updateDemoButtons();
if (on) {
closeStreams();
hideAppBanner();
let f = (await import("../demo-fixtures.js")).createDemoFixtures(location.origin, getLocale());
if (state.stressMode) f = (await import("../demo-stress.js")).createBreakUiStressFixtures(f);
cachedDemoTier2 = f.tier2Widget;
state.harnesses = f.harnesses;
syncAgents(f.harnesses);
Object.assign(state, {
approvals: f.approvals, selfPrRuns: f.selfPrRuns || [], aclRules: f.aclRules, sessions: f.sessions,
activeSessionId: f.sessions[0]?.id || "sess-flagship-01", messages: f.messages, touchedFiles: f.touchedFiles || [],
workspaceChanges: null, memoryItems: f.memoryItems || [], contextMeter: { ...f.contextMeter },
noemaTopology: f.noemaTopology || null, noemaShowAllLoci: false, noemaBusy: false,
});
setConnStatus("conn.demo", true);
await selectHarness("cloud-dev");
refreshSidebar();
refreshWorkbench();
rebuildChatForLocale(handleGenUiAction);
} else {
hideAppBanner();
resetLiveState();
await loadLiveFleet();
}
}
async function triggerDemoStream() {
if (!state.demoMode) await enableDemoMode(true);
await (await import("../demo-stream.js")).runDemoStreamShowcase({
onStart: () => { getStickyScroll()?.pinAndScroll({ smooth: false }); getStickyScroll()?.setStreaming(true); },
onEvent: (f) => handleStreamPayload(state.selectedHarnessId || "cloud-dev", f),
onComplete: (turnId) => {
getStickyScroll()?.setStreaming(false);
const msg = state.messages.find((m) => m.id === `turn:${turnId}`);
if (msg) { msg.streaming = false; msg.state = "TASK_STATE_COMPLETED"; }
pacedStreamFlush.flushNow();
syncActiveSessionSnapshot();
refreshWorkbench();
},
});
}
async function handleContextRollover() {
if (state.demoMode) {
const cur = getActiveSession(), nextId = `sess-rollover-${Date.now().toString(36)}`;
state.contextMeter = { ...state.contextMeter, inputTokens: 12_400, outputTokens: 640, cacheReadTokens: 11_800, rolloverRecommended: false, turn: 1 };
if (cur) cur.contextMeter = { ...state.contextMeter };
refreshWorkbench();
pushMsg({ state: "TASK_STATE_COMPLETED", text: t("pulse.rolloverDone", { session: nextId }) });
return;
}
if (!state.harnesses.length) return;
const cur = getActiveSession();
if (state.apiMode !== "daemon" || !cur?.id) { pushErr(state.apiMode !== "daemon" ? "Daemon session required" : "No active session"); return; }
let res;
try { res = await api.postSessionRollover(cur.id, {}); } catch (err) { pushErr(err instanceof Error ? err.message : t("banner.netErrorTitle")); return; }
if (!res.ok) { pushErr(errOf(res.data, res.status)); return; }
const p = res.data || {}, rs = p.session && typeof p.session === "object" ? p.session : null;
const newId = cleanLabel(p.newSessionId || p.new_session_id || rs?.sessionId || rs?.session_id || rs?.id);
if (!newId) { pushErr(t("banner.actionFailed", { status: res.status })); return; }
const next = normalizeDaemonSession(rs ? { ...rs, sessionId: newId } : { sessionId: newId, channel: cur.channel, branch: cur.branch }, cur.hostId || state.selectedHarnessId || "local", cur.channel || "dev");
if (p.meter || p.contextMeter || p.context_meter) next.contextMeter = normalizeMeter(p.meter || p.contextMeter || p.context_meter);
const idx = state.sessions.findIndex((s) => s.id === next.id);
idx >= 0 ? (state.sessions[idx] = next) : state.sessions.unshift(next);
state.activeSessionId = next.id;
state.messages = next.messages;
state.contextMeter = { ...next.contextMeter };
syncUi();
pushMsg({ state: "TASK_STATE_COMPLETED", text: t("pulse.rolloverDone", { session: next.id }) });
}
async function handleRunFederation(src, dst, prompt) {
if (!dst || !prompt) return;
const log = $("a2a-sse-log");
if (log) log.textContent = "";
if (state.demoMode) { appendSseLog(`${src} → ${dst}: ${prompt}`); appendSseLog(`${dst}: completed`); return; }
const res = await api.postA2aFederate(src, dst, prompt);
if (!res.ok) { appendSseLog(`ERROR ${res.status}: ${errOf(await res.json().catch(() => ({})), res.status)}`); return; }
await api.consumeSseResponse(res, (f) => handleStreamPayload(dst, f), appendSseLog);
}
return { getCachedDemoTier2, selectHarness, decideApproval, refreshApprovals, refreshWorkspaceChanges, triggerOpsControl, connectHarnessWebSocket, resetLiveState, loadLiveFleet, enableDemoMode, triggerDemoStream, handleContextRollover, handleRunFederation };
}
