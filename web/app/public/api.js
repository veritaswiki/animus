/**
 * Communication client (REST, Daemon Sessions/Changes/Approvals/SSE, A2A SSE & WS).
 */

export const A2A_CLIENT_CONSTANTS = Object.freeze({
  WIRE_VERSION: "1.0",
  MEDIA_TYPE: "application/a2a+json",
  EXT_GENUI_V1: "https://animus.wiki/extensions/genui/v1",
  EXT_GUARDED_APPROVAL_V1: "https://animus.wiki/extensions/guarded-approval/v1",
  MEDIA_TYPE_CARD: "application/vnd.animus.card+json",
  MEDIA_TYPE_UI_TEMPLATE: "application/vnd.animus.ui-template+json",
  MEDIA_TYPE_HTML_WIDGET_REF: "application/vnd.animus.html-widget-ref+json",
});

const WS_PING_INTERVAL_MS = 25_000;
const JSON_HEADERS = Object.freeze({ "content-type": "application/json" });
export const LONG_TASK_TIMEOUT_MS = 300_000;

export async function fetchWithTimeout(url, init = {}, timeoutMs = LONG_TASK_TIMEOUT_MS) {
  const externalSignal = init.signal;
  if (typeof AbortController === "undefined") return fetch(url, init);
  const controller = new AbortController();
  let timedOut = false;
  const timer = timeoutMs > 0 ? setTimeout(() => { timedOut = true; controller.abort(); }, timeoutMs) : null;
  const onAbort = () => controller.abort();
  if (externalSignal) {
    if (externalSignal.aborted) controller.abort();
    else externalSignal.addEventListener("abort", onAbort, { once: true });
  }
  try {
    return await fetch(url, { ...init, signal: controller.signal });
  } catch (err) {
    if (timedOut) {
      const e = new Error(`Request timed out after ${Math.round(timeoutMs / 1000)}s`);
      e.name = "TimeoutError";
      throw e;
    }
    throw err;
  } finally {
    if (timer !== null) clearTimeout(timer);
    if (externalSignal) externalSignal.removeEventListener("abort", onAbort);
  }
}

async function postJson(url, payload = {}, opts = null) {
  const init = {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(payload),
    ...(opts?.signal ? { signal: opts.signal } : {}),
  };
  const res = opts ? await fetchWithTimeout(url, init, opts.timeoutMs ?? LONG_TASK_TIMEOUT_MS) : await fetch(url, init);
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

async function getJsonOrNull(url) {
  try {
    const res = await fetch(url);
    return res.ok ? await res.json().catch(() => null) : null;
  } catch {
    return null;
  }
}

export const fetchPreferences = () => getJsonOrNull("/api/v1/preferences");

export async function patchPreferences(patch) {
  try {
    const res = await fetch("/api/v1/preferences", { method: "PATCH", headers: JSON_HEADERS, body: JSON.stringify(patch) });
    return res.ok ? await res.json() : null;
  } catch {
    return null;
  }
}

export async function fetchFleetAndAcl() {
  const [hRes, aclRes] = await Promise.all([fetch("/api/v1/harnesses"), fetch("/api/v1/acl")]);
  if (!hRes.ok) {
    const err = await hRes.json().catch(() => ({}));
    return {
      ok: false,
      status: hRes.status,
      error: err.detail || err.error?.message || (typeof err.error === "string" ? err.error : "") || hRes.statusText || "Failed to load fleet",
    };
  }
  const hData = await hRes.json();
  const aclData = aclRes.ok ? await aclRes.json() : { rules: [] };
  return { ok: true, harnesses: hData.harnesses || [], aclRules: aclData.rules || [] };
}

export async function fetchMeshHosts() {
  try {
    const res = await fetch("/api/v1/mesh/hosts");
    const data = await res.json().catch(() => ({}));
    if (!res.ok) return { ok: false, status: res.status, hosts: [], error: data.detail || data.error?.message || res.statusText || "Failed to load hosts" };
    return { ok: true, status: res.status, hosts: Array.isArray(data.hosts) ? data.hosts : [] };
  } catch (err) {
    return { ok: false, status: 0, hosts: [], error: err instanceof Error ? err.message : "" };
  }
}

export async function fetchSessions() {
  const data = await getJsonOrNull("/api/v1/sessions");
  return data ? { ok: true, status: 200, sessions: Array.isArray(data.sessions) ? data.sessions : [] } : { ok: false, status: 0, sessions: [] };
}

export async function createRemoteSession(payload = {}) {
  try {
    return await postJson("/api/v1/sessions", payload);
  } catch (err) {
    return { ok: false, status: 0, data: { detail: err instanceof Error ? err.message : "" } };
  }
}

export async function deleteRemoteSession(sessionId) {
  try {
    const res = await fetch(`/api/v1/sessions/${encodeURIComponent(sessionId)}`, { method: "DELETE" });
    return { ok: res.ok, status: res.status, data: await res.json().catch(() => ({})) };
  } catch {
    return { ok: false, status: 0, data: {} };
  }
}

export const postSessionPrompt = (sessionId, payload, opts = {}) =>
  postJson(`/api/v1/sessions/${encodeURIComponent(sessionId)}/prompt`, payload, opts);

export async function postSessionCancel(sessionId) {
  try {
    return await postJson(`/api/v1/sessions/${encodeURIComponent(sessionId)}/cancel`, {});
  } catch {
    return { ok: false, status: 0, data: {} };
  }
}

export async function fetchWorkspaceChanges(sessionId) {
  const q = sessionId ? `?sessionId=${encodeURIComponent(sessionId)}` : "";
  const data = await getJsonOrNull(`/api/v1/workspace/changes${q}`);
  if (!data || typeof data !== "object") return null;
  const raw = Array.isArray(data.files) ? data.files : Array.isArray(data.changes) ? data.changes : Array.isArray(data.modifiedFiles) ? data.modifiedFiles : [];
  return {
    branch: data.branch || data.head || "",
    clean: Boolean(data.clean ?? raw.length === 0),
    files: raw.map((f) => ({
      path: String(f.path || f.file || ""),
      status: String(f.status || f.kind || "M").toUpperCase().slice(0, 2),
      additions: Number(f.additions ?? f.added ?? 0),
      deletions: Number(f.deletions ?? f.removed ?? 0),
      diff: f.diff || f.patch || "",
      expanded: false,
    })),
  };
}

export async function fetchDaemonApprovals() {
  const data = await getJsonOrNull("/api/v1/approvals");
  return data && Array.isArray(data.approvals) ? data.approvals : null;
}

export const postDaemonApprovalDecision = (approvalId, decision, reason, diffSha256) =>
  postJson(`/api/v1/approvals/${encodeURIComponent(approvalId)}/decide`, {
    decision,
    reason: reason || undefined,
    diffSha256: diffSha256 || "",
  });

export async function fetchHarnessApprovals(harnessId) {
  const data = await getJsonOrNull(`/api/v1/harnesses/${encodeURIComponent(harnessId)}/approvals`);
  return data ? data.approvals || [] : null;
}

export const postApprovalDecision = (harnessId, approvalId, decision, reason) =>
  postJson(`/api/v1/harnesses/${encodeURIComponent(harnessId)}/approvals/${encodeURIComponent(approvalId)}/decide`, {
    decision,
    reason: reason || undefined,
  });

export const postOpsControl = (harnessId, payload) =>
  fetch(`/api/v1/harnesses/${encodeURIComponent(harnessId)}/ops`, {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(payload),
  });

export const postA2aStreamingMessage = (harnessId, text) =>
  fetch(`/a2a/${encodeURIComponent(harnessId)}/message:stream`, {
    method: "POST",
    headers: {
      "content-type": A2A_CLIENT_CONSTANTS.MEDIA_TYPE,
      "A2A-Version": A2A_CLIENT_CONSTANTS.WIRE_VERSION,
      "A2A-Extensions": `${A2A_CLIENT_CONSTANTS.EXT_GENUI_V1},${A2A_CLIENT_CONSTANTS.EXT_GUARDED_APPROVAL_V1}`,
    },
    body: JSON.stringify({
      tenant: harnessId,
      message: { messageId: crypto.randomUUID(), role: "ROLE_USER", parts: [{ text, mediaType: "text/plain" }] },
    }),
  });

export const postA2aFederate = (sourceHarnessId, targetHarnessId, prompt) =>
  fetch("/api/v1/a2a/federate", {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify({ sourceHarnessId, targetHarnessId, prompt }),
  });

export const postCreateEnrollment = (channel, suggestedId) =>
  postJson("/api/v1/harnesses/enrollments", { channel, suggestedId });

export async function fetchHostAgents(hostId) {
  const data = await getJsonOrNull(`/api/hosts/${encodeURIComponent(hostId)}/agents`);
  return data && Array.isArray(data.agents) ? data.agents : null;
}

export const postMeshDispatch = (payload, opts = {}) => postJson("/api/mesh/dispatch", payload, opts);

export const postMeshSessionAction = (hostId, sessionId, action, payload = {}, opts = {}) =>
  postJson(`/api/mesh/sessions/${encodeURIComponent(hostId)}/${encodeURIComponent(sessionId)}/${encodeURIComponent(action)}`, payload, opts);

export const postMeshHotReload = (hostId, payload = {}) =>
  postJson(`/api/mesh/hosts/${encodeURIComponent(hostId)}/hot-reload`, payload);

export async function fetchNoemaTopology() {
  const res = await fetch("/api/noema/topology");
  const data = await res.json().catch(() => null);
  return { ok: res.ok, status: res.status, data };
}

export const postNoemaSpawn = (payload = {}) => postJson("/api/noema/loci/spawn", payload);
export const postNoemaPromote = (id, payload = {}) => postJson(`/api/noema/loci/${encodeURIComponent(id)}/promote`, payload);
export const postNoemaRetire = (id, payload = {}) => postJson(`/api/noema/loci/${encodeURIComponent(id)}/retire`, payload);
export const postNoemaMitosis = (payload = {}) => postJson("/api/noema/mitosis", payload);

export function openDaemonEventsSse(callbacks = {}) {
  if (typeof EventSource === "undefined") return null;
  let closed = false;
  const es = new EventSource("/api/v1/events");
  es.addEventListener("open", () => { if (!closed) callbacks.onOpen?.(); });
  es.addEventListener("message", (ev) => {
    if (closed || !ev.data || ev.data === "keepalive") return;
    try { callbacks.onEvent?.(JSON.parse(ev.data)); } catch { /* ignore */ }
  });
  es.addEventListener("error", () => { if (!closed) callbacks.onError?.(); });
  return { close() { closed = true; es.close(); } };
}

export async function consumeSseResponse(response, onFrame, onRawJson) {
  const reader = response.body?.getReader();
  if (!reader) return;
  const decoder = new TextDecoder();
  let buf = "";
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });
    let idx;
    while ((idx = buf.indexOf("\n\n")) !== -1) {
      const rawBlock = buf.slice(0, idx);
      buf = buf.slice(idx + 2);
      const dataLines = rawBlock.split("\n").filter((l) => l.startsWith("data:")).map((l) => l.slice(5).trim());
      if (dataLines.length === 0) continue;
      const jsonStr = dataLines.join("\n");
      onRawJson?.(jsonStr);
      try {
        const frame = JSON.parse(jsonStr);
        onFrame?.(frame.result || frame);
      } catch { /* ignore */ }
    }
  }
}

export async function openHarnessWebSocket(harnessId, callbacks) {
  const res = await fetch("/api/v1/ws-ticket", {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify({ targetScope: `harness:${harnessId}` }),
  });
  if (!res.ok) { callbacks.onAuthError?.(); return null; }
  const { ticket } = await res.json();
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(`${proto}//${location.host}/api/v1/harnesses/${encodeURIComponent(harnessId)}/ws`, [
    "animus-v1",
    `animus-ticket.${ticket}`,
  ]);
  let closed = false;
  const pingTimer = setInterval(() => {
    if (!closed && ws.readyState === WebSocket.OPEN) ws.send("ping");
  }, WS_PING_INTERVAL_MS);
  const cleanup = () => { closed = true; clearInterval(pingTimer); };
  ws.addEventListener("open", () => { if (!closed) callbacks.onOpen?.(harnessId); });
  ws.addEventListener("close", () => { const wasActive = !closed; cleanup(); if (wasActive) callbacks.onClose?.(harnessId); });
  ws.addEventListener("message", (ev) => {
    if (closed || ev.data === "pong") return;
    try { callbacks.onFrame?.(harnessId, JSON.parse(ev.data)); } catch { /* ignore */ }
  });
  return {
    harnessId,
    close() {
      cleanup();
      if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) ws.close();
    },
  };
}
