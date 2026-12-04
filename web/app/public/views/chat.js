/**
 * Incremental Editorial Chat & Always-On GenUI Stream view.
 *
 * - Reuses existing DOM nodes and Tier 2 sandboxed iframes by stable message key so
 *   incoming chunks NEVER tear down or recreate existing sibling nodes or iframes.
 * - Integrates Paced Semantic Streaming Markdown, Layer-1 Thinking disclosure,
 *   Layer-2/3 Tool Activity Groups, Tier 1 GenUI cards, and Smart Sticky Scroll.
 */

import { A2A_CLIENT_CONSTANTS } from "../api.js";
import { disposeTier2WidgetsIn, renderCardSchema, renderTier2Widget } from "../genui.js";
import { formatTaskState, t } from "../i18n/index.js";
import { $, resolveMessageKey, state, upsertMessage } from "../store.js";
import { patchStreamingMarkdown } from "./markdown-stream.js";
import { renderSelfPrCompactCard } from "./self-pr.js";
import {
  createSmartStickyScroll,
  patchThinkingBlock,
  patchToolActivityGroup,
  renderThinkingBlock,
  renderToolActivityGroup,
  syncAllThinkingBlocks,
} from "./streaming.js";

const renderedNodes = new Map();
let stickyScroll = null;

export function initChatStickyScroll() {
  const container = $("chat-stream");
  const jumpBtn = $("jump-latest-btn");
  const jumpDot = $("jump-latest-dot");
  if (!container) return null;
  stickyScroll = createSmartStickyScroll(container, jumpBtn, jumpDot);
  return stickyScroll;
}

export function getChatStickyScroll() {
  return stickyScroll;
}

export function refreshAllThinkingBlocks() {
  syncAllThinkingBlocks();
}

function ensureColumn(container) {
  let col = container.querySelector?.(".stream-column");
  if (!col) {
    col = document.createElement("div");
    col.className = "stream-column";
    container.appendChild(col);
  }
  return col;
}

function formatMessageMeta(msg) {
  const timeStr = new Date(msg.ts || Date.now()).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
  if (msg.state) {
    const clean = formatTaskState(msg.state);
    return clean ? `${clean} · ${timeStr}` : timeStr;
  }
  return timeStr;
}

function buildChatTurn(msg, onGenUiAction) {
  const isUser = msg.role === "ROLE_USER";
  const turn = document.createElement("article");
  turn.className = `msg-turn ${isUser ? "user" : "agent"}`;
  turn.dataset.messageId = msg.id;
  turn.setAttribute("data-animus-role", isUser ? "user" : "assistant");

  if (!isUser) {
    const header = document.createElement("div");
    header.className = "msg-header";
    const author = document.createElement("div");
    author.className = "msg-author";
    const dot = document.createElement("span");
    dot.className = `status-dot ${msg.streaming ? "running" : "ok"}`;
    const who = document.createElement("span");
    who.className = "truncate";
    who.textContent = msg.authorLabel || msg.harnessId || t("chat.assistant");
    author.append(dot, who);

    const metaRight = document.createElement("span");
    metaRight.className = "msg-meta-right tabular";
    metaRight.textContent = formatMessageMeta(msg);
    header.append(author, metaRight);
    turn.appendChild(header);
  }

  // Layer 1: Thinking block
  if (msg.thinking) {
    const thinkEl = renderThinkingBlock(msg.thinking);
    thinkEl.__thinkingRef = msg.thinking;
    turn.appendChild(thinkEl);
  }

  // Layer 2 & 3: Grouped tool activity timelines
  if (Array.isArray(msg.toolGroups) && msg.toolGroups.length > 0) {
    const groupsWrap = document.createElement("div");
    groupsWrap.className = "tool-groups-wrap";
    for (const grp of msg.toolGroups) {
      const grpEl = renderToolActivityGroup(grp, (step, parentGroup) =>
        onGenUiAction?.({
          actionId: "tool.inspect",
          payload: { step, group: parentGroup },
        }),
      );
      groupsWrap.appendChild(grpEl);
    }
    turn.appendChild(groupsWrap);
  }

  // Markdown prose body (editorial streaming)
  if (msg.text !== undefined && msg.text !== "") {
    const mdRoot = document.createElement("div");
    mdRoot.className = "md-root";
    patchStreamingMarkdown(mdRoot, msg.text, (artifactPayload) =>
      onGenUiAction?.({ actionId: "artifact.open", payload: artifactPayload }),
    );
    turn.appendChild(mdRoot);
  }

  if (msg.card) {
    turn.appendChild(renderCardSchema(msg.card, onGenUiAction));
  }
  if (msg.selfPrRun) {
    turn.appendChild(
      renderSelfPrCompactCard(msg.selfPrRun, {
        onInspect: (run) =>
          onGenUiAction?.({
            actionId: `selfpr.inspect:${run.runId}`,
            payload: { run },
          }),
      }),
    );
  }
  if (msg.tier2) {
    turn.appendChild(renderTier2Widget(msg.tier2, onGenUiAction));
  }
  return turn;
}

function updateChatTurnInPlace(turn, msg, onGenUiAction) {
  const metaRight = turn.querySelector?.(".msg-meta-right");
  if (metaRight) metaRight.textContent = formatMessageMeta(msg);

  const authorDot = turn.querySelector?.(".status-dot");
  if (authorDot && msg.role !== "ROLE_USER") {
    authorDot.className = `status-dot ${msg.streaming ? "running" : "ok"}`;
  }

  if (msg.thinking) {
    let thinkEl = turn.querySelector?.(".thinking-block");
    if (!thinkEl) {
      thinkEl = renderThinkingBlock(msg.thinking);
      turn.appendChild(thinkEl);
    }
    thinkEl.__thinkingRef = msg.thinking;
    patchThinkingBlock(thinkEl, msg.thinking);
  }

  if (Array.isArray(msg.toolGroups) && msg.toolGroups.length > 0) {
    let groupsWrap = turn.querySelector?.(".tool-groups-wrap");
    if (!groupsWrap) {
      groupsWrap = document.createElement("div");
      groupsWrap.className = "tool-groups-wrap";
      turn.appendChild(groupsWrap);
    }
    const inspectCb = (step, parentGroup) =>
      onGenUiAction?.({ actionId: "tool.inspect", payload: { step, group: parentGroup } });

    const existingMap = groupsWrap.__groupNodes || new Map();
    for (const grp of msg.toolGroups) {
      const gKey = grp.group_id || grp.groupId || "default";
      let gEl = existingMap.get(gKey);
      if (!gEl || gEl.parentNode !== groupsWrap) {
        gEl = renderToolActivityGroup(grp, inspectCb);
        existingMap.set(gKey, gEl);
        groupsWrap.appendChild(gEl);
      } else {
        patchToolActivityGroup(gEl, grp, inspectCb);
      }
    }
    groupsWrap.__groupNodes = existingMap;
  }

  if (msg.text !== undefined) {
    let mdRoot = turn.querySelector?.(".md-root");
    if (!mdRoot && msg.text) {
      mdRoot = document.createElement("div");
      mdRoot.className = "md-root";
      turn.appendChild(mdRoot);
    }
    if (mdRoot) {
      patchStreamingMarkdown(mdRoot, msg.text, (artifactPayload) =>
        onGenUiAction?.({ actionId: "artifact.open", payload: artifactPayload }),
      );
    }
  }
}

export function renderChatStream(onGenUiAction, container = $("chat-stream")) {
  if (!container) return;
  if (state.messages.length === 0) {
    disposeTier2WidgetsIn(container);
    renderedNodes.clear();
    container.textContent = "";

    const col = ensureColumn(container);
    const empty = document.createElement("div");
    empty.className = "chat-empty chat-empty-state";
    const h2 = document.createElement("h2");
    h2.textContent = t("chat.emptyTitle");
    const p = document.createElement("p");
    p.textContent = t("chat.emptyBody");
    const acts = document.createElement("div");
    acts.className = "chat-empty-actions";

    const demoBtn = document.createElement("button");
    demoBtn.type = "button";
    demoBtn.className = "btn btn-primary";
    demoBtn.textContent = t("chat.emptyActionDemo");
    demoBtn.addEventListener("click", () =>
      onGenUiAction?.({ actionId: "app.openDemo", payload: null }),
    );
    const pairBtn = document.createElement("button");
    pairBtn.type = "button";
    pairBtn.className = "btn";
    pairBtn.textContent = t("chat.emptyActionPair");
    pairBtn.addEventListener("click", () =>
      onGenUiAction?.({ actionId: "app.openPair", payload: null }),
    );
    acts.append(demoBtn, pairBtn);
    empty.append(h2, p, acts);
    col.appendChild(empty);
    return;
  }

  const col = ensureColumn(container);
  const emptyEl = col.querySelector?.(".chat-empty-state");
  if (emptyEl) emptyEl.remove();

  const activeIds = new Set();
  for (const msg of state.messages) {
    if (!msg.id) msg.id = resolveMessageKey(msg);
    activeIds.add(msg.id);
    const existing = renderedNodes.get(msg.id);
    if (existing && existing.isConnected !== false && existing.parentNode === col) {
      updateChatTurnInPlace(existing, msg, onGenUiAction);
    } else {
      const turn = buildChatTurn(msg, onGenUiAction);
      renderedNodes.set(msg.id, turn);
      col.appendChild(turn);
    }
  }

  // Only prune removed messages; sibling turns & Tier 2 iframes stay untouched!
  for (const [id, node] of renderedNodes.entries()) {
    if (!activeIds.has(id)) {
      disposeTier2WidgetsIn(node);
      node.remove?.();
      renderedNodes.delete(id);
    }
  }

  if (stickyScroll) {
    stickyScroll.onStreamContentUpdated();
  } else {
    container.scrollTop = container.scrollHeight;
  }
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

export function rebuildChatForLocale(onGenUiAction, container = $("chat-stream")) {
  if (!container) return;
  disposeTier2WidgetsIn(container);
  renderedNodes.clear();
  container.textContent = "";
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

/**
 * Decodes both canonical v0.3.0 DaemonStreamEvent frames (`thinking_delta`, `thinking_summary`,
 * `tool_activity_group`, `text_delta`, `gen_ui_card`, `gen_ui_widget`, `context_meter_updated`,
 * `approval_requested`) and A2A v1.0.1 StreamResponse frames (`statusUpdate`, `artifactUpdate`, `message`).
 */
export function decodeStreamResponsePayload(harnessId, payload, callbacks) {
  const { onAppend, onApprovalNeeded, onMeterUpdated } = callbacks || {};
  if (!payload || typeof payload !== "object") return;

  // Canonical v0.3.0 DaemonStreamEvent frames
  if (typeof payload.event === "string") {
    const turnKey = payload.turn_id || `${payload.session_id || harnessId}:turn-${payload.turn || 1}`;
    const existing = state.messages.find((m) => m.id === `turn:${turnKey}`);

    if (payload.event === "thinking_delta") {
      const prevThinking = existing?.thinking || {
        status: "thinking",
        text: "",
        elapsedMs: 0,
        phaseLabel: "",
      };
      onAppend({
        turnId: turnKey,
        role: "ROLE_AGENT",
        harnessId,
        streaming: true,
        thinking: {
          ...prevThinking,
          status: "thinking",
          phaseLabel: payload.phase_label || prevThinking.phaseLabel,
          text: `${prevThinking.text || ""}${payload.delta || ""}`,
          elapsedMs: payload.elapsed_ms ?? prevThinking.elapsedMs,
        },
        ts: existing?.ts || Date.now(),
      });
      return;
    }

    if (payload.event === "thinking_summary") {
      const prevThinking = existing?.thinking || { text: "" };
      onAppend({
        turnId: turnKey,
        role: "ROLE_AGENT",
        harnessId,
        thinking: {
          ...prevThinking,
          status: "summarized",
          summary: payload.summary || "",
          durationMs: payload.duration_ms ?? prevThinking.elapsedMs ?? 0,
          fullTextLen: payload.full_text_len ?? (prevThinking.text || "").length,
        },
        ts: existing?.ts || Date.now(),
      });
      return;
    }

    if (payload.event === "tool_activity_group") {
      const prevGroups = Array.isArray(existing?.toolGroups) ? [...existing.toolGroups] : [];
      const gIdx = prevGroups.findIndex((g) => (g.group_id || g.groupId) === payload.group_id);
      const nextGroup = { ...payload };
      if (gIdx >= 0) prevGroups[gIdx] = { ...prevGroups[gIdx], ...nextGroup };
      else prevGroups.push(nextGroup);
      onAppend({
        turnId: turnKey,
        role: "ROLE_AGENT",
        harnessId,
        streaming: payload.status === "running",
        toolGroups: prevGroups,
        ts: existing?.ts || Date.now(),
      });
      return;
    }

    if (payload.event === "text_delta") {
      const prevText = existing?.text || "";
      const prevThinking = existing?.thinking;
      const finalizedThinking =
        prevThinking && prevThinking.status === "thinking"
          ? {
              ...prevThinking,
              status: "summarized",
              durationMs: prevThinking.durationMs || prevThinking.elapsedMs || 0,
            }
          : prevThinking;
      onAppend({
        turnId: turnKey,
        role: "ROLE_AGENT",
        harnessId,
        streaming: true,
        ...(finalizedThinking ? { thinking: finalizedThinking } : {}),
        text: `${prevText}${payload.delta || ""}`,
        ts: existing?.ts || Date.now(),
      });
      return;
    }

    if (payload.event === "gen_ui_card" && payload.card) {
      onAppend({
        artifactId: payload.artifact_ref?.ui_artifact_id,
        role: "ROLE_AGENT",
        harnessId,
        card: payload.card,
        ts: Date.now(),
      });
      return;
    }

    if (payload.event === "gen_ui_widget" && payload.widget) {
      onAppend({
        artifactId: payload.artifact_ref?.ui_artifact_id,
        role: "ROLE_AGENT",
        harnessId,
        tier2: payload.widget,
        ts: Date.now(),
      });
      return;
    }

    if (payload.event === "context_meter_updated" && payload.meter) {
      onMeterUpdated?.(payload.meter);
      return;
    }

    if (payload.event === "approval_requested") {
      onApprovalNeeded?.();
      return;
    }
  }

  // Standard A2A v1.0.1 StreamResponse frames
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
      text: txt || formatTaskState(st?.state),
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
