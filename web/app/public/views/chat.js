/**
 * Incremental append-only Chat & Always-On GenUI Stream view.
 *
 * Reuses existing DOM nodes and Tier 2 sandboxed iframes by stable `messageId` / `artifactId`
 * so arriving messages NEVER tear down or recreate existing Tier 2 iframes.
 */

import { A2A_CLIENT_CONSTANTS } from "../api.js";
import { disposeTier2WidgetsIn, renderCardSchema, renderTier2Widget } from "../genui.js";
import { $, resolveMessageKey, state, upsertMessage } from "../store.js";
import { renderSelfPrCard } from "./self-pr.js";

const renderedNodes = new Map();

function buildChatBubble(msg, onGenUiAction) {
  const bubble = document.createElement("div");
  bubble.className = `msg-bubble ${msg.role === "ROLE_USER" ? "user" : "agent"}`;
  bubble.dataset.messageId = msg.id;

  const meta = document.createElement("div");
  meta.className = "msg-meta";
  const who = document.createElement("strong");
  who.textContent = msg.role === "ROLE_USER" ? "Operator" : msg.harnessId || "Animus Harness";
  const ts = document.createElement("span");
  ts.className = "msg-ts";
  ts.textContent = msg.state || new Date(msg.ts || Date.now()).toLocaleTimeString();
  meta.append(who, ts);
  bubble.appendChild(meta);

  if (msg.text) {
    const p = document.createElement("div");
    p.className = "msg-text";
    p.textContent = msg.text;
    bubble.appendChild(p);
  }
  if (msg.card) {
    bubble.appendChild(renderCardSchema(msg.card, onGenUiAction));
  }
  if (msg.selfPrRun) {
    bubble.appendChild(
      renderSelfPrCard(msg.selfPrRun, {
        onApprove: (run) =>
          onGenUiAction?.({
            actionId: `selfpr.approve:${run.approvalChallengeId || run.runId}`,
            payload: { run },
          }),
        onReject: (run) =>
          onGenUiAction?.({
            actionId: `selfpr.reject:${run.approvalChallengeId || run.runId}`,
            payload: { run },
          }),
        onHotReload: (run) =>
          onGenUiAction?.({
            actionId: `selfpr.hot_reload:${run.runId}`,
            payload: { run },
          }),
      }),
    );
  }
  if (msg.tier2) {
    bubble.appendChild(renderTier2Widget(msg.tier2, onGenUiAction));
  }
  return bubble;
}

function updateChatBubbleInPlace(bubble, msg) {
  const ts = bubble.querySelector(".msg-ts");
  if (ts) {
    ts.textContent = msg.state || new Date(msg.ts || Date.now()).toLocaleTimeString();
  }
  if (msg.text !== undefined) {
    let textEl = bubble.querySelector(".msg-text");
    if (!textEl && msg.text) {
      textEl = document.createElement("div");
      textEl.className = "msg-text";
      bubble.appendChild(textEl);
    }
    if (textEl) textEl.textContent = msg.text;
  }
}

export function renderChatStream(onGenUiAction, container = $("chat-stream")) {
  if (!container) return;
  if (state.messages.length === 0) {
    disposeTier2WidgetsIn(container);
    renderedNodes.clear();
    container.textContent = "";
    const empty = document.createElement("div");
    empty.className = "card muted chat-empty-state";
    empty.textContent =
      "Select an online harness and send an A2A v1.0 message. Tier 1 CardSchema cards and Tier 2 null-origin sandboxed widgets render live here.";
    container.appendChild(empty);
    return;
  }

  const emptyEl = container.querySelector(".chat-empty-state");
  if (emptyEl) emptyEl.remove();

  const activeIds = new Set();
  for (const msg of state.messages) {
    if (!msg.id) msg.id = resolveMessageKey(msg);
    activeIds.add(msg.id);
    const existing = renderedNodes.get(msg.id);
    if (existing && existing.isConnected !== false && existing.parentNode === container) {
      updateChatBubbleInPlace(existing, msg);
    } else {
      const bubble = buildChatBubble(msg, onGenUiAction);
      renderedNodes.set(msg.id, bubble);
      container.appendChild(bubble);
    }
  }

  // Only prune removed messages; sibling bubbles & Tier 2 iframes remain untouched!
  for (const [id, node] of renderedNodes.entries()) {
    if (!activeIds.has(id)) {
      disposeTier2WidgetsIn(node);
      node.remove?.();
      renderedNodes.delete(id);
    }
  }
  container.scrollTop = container.scrollHeight;
}

export function appendChatMessage(entry, onGenUiAction, container = $("chat-stream")) {
  upsertMessage(entry);
  renderChatStream(onGenUiAction, container);
}

export function clearChatStream(onGenUiAction, container = $("chat-stream")) {
  if (container) {
    disposeTier2WidgetsIn(container);
    container.textContent = "";
  }
  renderedNodes.clear();
  state.messages = [];
  renderChatStream(onGenUiAction, container);
}

export function appendSseLog(text) {
  const box = $("a2a-sse-log");
  if (!box) return;
  const item = document.createElement("div");
  item.className = "sse-entry";
  item.textContent = text;
  box.appendChild(item);
  box.scrollTop = box.scrollHeight;
}

export function decodeStreamResponsePayload(harnessId, payload, { onAppend, onApprovalNeeded }) {
  if (!payload || typeof payload !== "object") return;

  if (payload.statusUpdate) {
    const st = payload.statusUpdate.status;
    const msgId = st?.message?.messageId;
    const txt = (st?.message?.parts || [])
      .filter((p) => typeof p.text === "string")
      .map((p) => p.text)
      .join("\n");
    onAppend({
      messageId: msgId,
      role: "ROLE_AGENT",
      harnessId,
      state: st?.state,
      text: txt || `Task state → ${st?.state}`,
      ts: Date.now(),
    });
    if (st?.state === "TASK_STATE_INPUT_REQUIRED") {
      onApprovalNeeded?.();
    }
    return;
  }

  if (payload.artifactUpdate) {
    const artifact = payload.artifactUpdate.artifact;
    const artifactId = artifact?.artifactId;
    const parts = artifact?.parts || [];
    parts.forEach((part, idx) => {
      const partKey = artifactId ? `${artifactId}:${idx}` : undefined;
      if (part.mediaType === A2A_CLIENT_CONSTANTS.MEDIA_TYPE_CARD && part.data) {
        onAppend({ artifactId: partKey, role: "ROLE_AGENT", harnessId, card: part.data, ts: Date.now() });
      } else if (part.mediaType === A2A_CLIENT_CONSTANTS.MEDIA_TYPE_UI_TEMPLATE && part.data) {
        onAppend({
          artifactId: partKey,
          role: "ROLE_AGENT",
          harnessId,
          tier2: { kind: "ui_template", ...part.data },
          ts: Date.now(),
        });
      } else if (
        part.mediaType === A2A_CLIENT_CONSTANTS.MEDIA_TYPE_HTML_WIDGET_REF &&
        part.data?.html
      ) {
        onAppend({
          artifactId: partKey,
          role: "ROLE_AGENT",
          harnessId,
          tier2: { kind: "html_widget", ...part.data },
          ts: Date.now(),
        });
      }
    });
    return;
  }

  if (payload.message) {
    const txt = (payload.message.parts || [])
      .filter((p) => typeof p.text === "string")
      .map((p) => p.text)
      .join("\n");
    if (txt) {
      onAppend({
        messageId: payload.message.messageId,
        role: "ROLE_AGENT",
        harnessId,
        text: txt,
        ts: Date.now(),
      });
    }
  }
}
