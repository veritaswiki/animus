/**
 * Communication client (REST API, Preferences API, A2A SSE streaming, and WS ticket sessions)
 * for the Animus Web Console SPA.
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

export async function fetchPreferences() {
  try {
    const res = await fetch("/api/v1/preferences");
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function patchPreferences(patch) {
  try {
    const res = await fetch("/api/v1/preferences", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(patch),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchFleetAndAcl() {
  const [hRes, aclRes] = await Promise.all([fetch("/api/v1/harnesses"), fetch("/api/v1/acl")]);
  if (!hRes.ok) {
    const errBody = await hRes.json().catch(() => ({}));
    const detail =
      errBody.detail ||
      errBody.error?.message ||
      (typeof errBody.error === "string" ? errBody.error : "") ||
      hRes.statusText ||
      "Failed to load fleet";
    return { ok: false, status: hRes.status, error: detail };
  }
  const hData = await hRes.json();
  const aclData = aclRes.ok ? await aclRes.json() : { rules: [] };
  return {
    ok: true,
    harnesses: hData.harnesses || [],
    aclRules: aclData.rules || [],
  };
}

export async function fetchHarnessApprovals(harnessId) {
  const res = await fetch(`/api/v1/harnesses/${encodeURIComponent(harnessId)}/approvals`);
  if (!res.ok) return null;
  const data = await res.json();
  return data.approvals || [];
}

export async function postApprovalDecision(harnessId, approvalId, decision, reason) {
  const res = await fetch(
    `/api/v1/harnesses/${encodeURIComponent(harnessId)}/approvals/${encodeURIComponent(approvalId)}/decide`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ decision, reason: reason || undefined }),
    },
  );
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function postOpsControl(harnessId, payload) {
  return fetch(`/api/v1/harnesses/${encodeURIComponent(harnessId)}/ops`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
}

export async function postA2aStreamingMessage(harnessId, text) {
  return fetch(`/a2a/${encodeURIComponent(harnessId)}/message:stream`, {
    method: "POST",
    headers: {
      "content-type": A2A_CLIENT_CONSTANTS.MEDIA_TYPE,
      "A2A-Version": A2A_CLIENT_CONSTANTS.WIRE_VERSION,
      "A2A-Extensions": `${A2A_CLIENT_CONSTANTS.EXT_GENUI_V1},${A2A_CLIENT_CONSTANTS.EXT_GUARDED_APPROVAL_V1}`,
    },
    body: JSON.stringify({
      tenant: harnessId,
      message: {
        messageId: crypto.randomUUID(),
        role: "ROLE_USER",
        parts: [{ text, mediaType: "text/plain" }],
      },
    }),
  });
}

export async function postA2aFederate(sourceHarnessId, targetHarnessId, prompt) {
  return fetch("/api/v1/a2a/federate", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ sourceHarnessId, targetHarnessId, prompt }),
  });
}

export async function postCreateEnrollment(channel, suggestedId) {
  const res = await fetch("/api/v1/harnesses/enrollments", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ channel, suggestedId }),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function fetchHostAgents(hostId) {
  const res = await fetch(`/api/hosts/${encodeURIComponent(hostId)}/agents`);
  if (!res.ok) return null;
  const data = await res.json().catch(() => ({}));
  return Array.isArray(data.agents) ? data.agents : [];
}

export async function postMeshDispatch(payload) {
  const res = await fetch("/api/mesh/dispatch", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function postMeshSessionAction(hostId, sessionId, action, payload = {}) {
  const res = await fetch(
    `/api/mesh/sessions/${encodeURIComponent(hostId)}/${encodeURIComponent(sessionId)}/${encodeURIComponent(action)}`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(payload),
    },
  );
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function postMeshHotReload(hostId, payload = {}) {
  const res = await fetch(`/api/mesh/hosts/${encodeURIComponent(hostId)}/hot-reload`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function fetchNoemaTopology() {
  const res = await fetch("/api/noema/topology");
  if (!res.ok) {
    const data = await res.json().catch(() => ({}));
    return { ok: false, status: res.status, data };
  }
  const data = await res.json().catch(() => null);
  return { ok: true, status: res.status, data };
}

export async function postNoemaSpawn(payload = {}) {
  const res = await fetch("/api/noema/loci/spawn", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function postNoemaPromote(locusId, payload = {}) {
  const res = await fetch(`/api/noema/loci/${encodeURIComponent(locusId)}/promote`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function postNoemaRetire(locusId, payload = {}) {
  const res = await fetch(`/api/noema/loci/${encodeURIComponent(locusId)}/retire`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
}

export async function postNoemaMitosis(payload = {}) {
  const res = await fetch("/api/noema/mitosis", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json().catch(() => ({}));
  return { ok: res.ok, status: res.status, data };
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
      const dataLines = rawBlock
        .split("\n")
        .filter((l) => l.startsWith("data:"))
        .map((l) => l.slice(5).trim());
      if (dataLines.length === 0) continue;
      const jsonStr = dataLines.join("\n");
      onRawJson?.(jsonStr);
      try {
        const frame = JSON.parse(jsonStr);
        onFrame?.(frame.result || frame);
      } catch {
        // Ignore malformed SSE comment frames
      }
    }
  }
}

export async function openHarnessWebSocket(harnessId, callbacks) {
  const targetScope = `harness:${harnessId}`;
  const res = await fetch("/api/v1/ws-ticket", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ targetScope }),
  });
  if (!res.ok) {
    callbacks.onAuthError?.();
    return null;
  }
  const { ticket } = await res.json();
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const wsUrl = `${proto}//${location.host}/api/v1/harnesses/${encodeURIComponent(harnessId)}/ws`;

  const ws = new WebSocket(wsUrl, ["animus-v1", `animus-ticket.${ticket}`]);
  let closed = false;
  const pingTimer = setInterval(() => {
    if (!closed && ws.readyState === WebSocket.OPEN) {
      ws.send("ping");
    }
  }, WS_PING_INTERVAL_MS);

  const cleanup = () => {
    closed = true;
    clearInterval(pingTimer);
  };

  ws.addEventListener("open", () => {
    if (!closed) callbacks.onOpen?.(harnessId);
  });
  ws.addEventListener("close", () => {
    const wasActive = !closed;
    cleanup();
    if (wasActive) callbacks.onClose?.(harnessId);
  });
  ws.addEventListener("message", (ev) => {
    if (closed || ev.data === "pong") return;
    try {
      const frame = JSON.parse(ev.data);
      callbacks.onFrame?.(harnessId, frame);
    } catch {
      // Ignore non-JSON keepalive frames
    }
  });

  return {
    harnessId,
    close() {
      cleanup();
      if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) {
        ws.close();
      }
    },
  };
}
