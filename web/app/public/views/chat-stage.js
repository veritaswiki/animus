// Empty Session Stage, Inline Approval Gate Cards, Live Run Status & Inline Error Blocks.
import { renderDiffPreview } from "../genui.js";
import { t } from "../i18n/index.js";
import { cleanLabel, el, state } from "../store.js";
import { classifyAgentReadiness, formatProviderLabel, getHostAgents } from "./mesh.js";

const STARTER_KEYS = ["chat.starterWorkspace", "chat.starterChecks", "chat.starterArchitecture"];
const PHASE_KEYS = {
  thinking: "run.phaseThinking",
  tool: "run.phaseTool",
  generating: "run.phaseGenerating",
  approval: "run.phaseApproval",
};

export const formatRunPhaseLabel = (phase) => t(PHASE_KEYS[phase] || "run.phaseConnecting");
export const formatElapsedTenths = (startedAt, now = Date.now()) =>
  `${(Math.max(0, Number(now) - Number(startedAt || now)) / 1000).toFixed(1)}s`;

export function renderRunStatusStrip(msg) {
  const strip = el("div", "turn-run-status");
  strip.append(
    el("span", "status-dot running"),
    el("span", "turn-run-phase", formatRunPhaseLabel(msg.phase)),
    el("span", "turn-run-elapsed tabular", formatElapsedTenths(msg.runStartedAt || msg.ts)),
  );
  return strip;
}

export function renderInlineErrorBox(msg, onGenUiAction) {
  const box = el("div", "turn-error-box");
  const copy = el("div", "turn-error-copy");
  copy.append(el("div", "turn-error-title", t("run.errorTitle")), el("div", "", msg.errorDetail || t("state.failed")));
  box.appendChild(copy);
  if (msg.retryPrompt) {
    const retryBtn = el("button", "btn btn-sm", t("banner.retry"));
    retryBtn.type = "button";
    retryBtn.addEventListener("click", () =>
      onGenUiAction?.({ actionId: "chat.retry", payload: { prompt: msg.retryPrompt, messageId: msg.id } }),
    );
    box.appendChild(retryBtn);
  }
  return box;
}

export function buildInlineApprovalCard(item, onGenUiAction) {
  const status = String(item.status || "pending").toLowerCase();
  const isPending = status === "pending";
  const card = el("div", `inline-approval-card${isPending ? "" : " is-resolved"}`);
  card.dataset.approvalId = String(item.approvalId || "");
  const head = el("div", "approval-head");
  const title = item.challenge?.summary || item.summary || item.action || t("approvals.heading");
  const stCls = status === "approved" ? "approved" : status === "rejected" ? "rejected" : "pending";
  const stTxt = status === "approved" ? t("approvals.statusApproved") : status === "rejected" ? t("approvals.statusRejected") : t("approvals.statusPending");
  head.append(el("strong", "approval-title", title), el("span", `approval-status ${stCls}`, stTxt));
  card.appendChild(head);
  if (item.action && item.action !== title) card.appendChild(el("div", "muted", item.action));

  const preview = item.challenge?.diffPreview || item.diffPreview || item.diff || item.command || "";
  if (preview) {
    card.appendChild(/^(?:---|\+\+\+|@@|\+|-)/m.test(preview) && preview.includes("\n") ? renderDiffPreview(preview) : el("pre", "inline-approval-cmd", preview));
  }
  if (isPending && item.approvalId) {
    const bar = el("div", "action-bar");
    for (const [act, cls, lbl] of [["approve", "btn btn-primary btn-sm", "approvals.approve"], ["reject", "btn btn-danger btn-sm", "approvals.reject"]]) {
      const btn = el("button", cls, t(lbl));
      btn.type = "button";
      btn.addEventListener("click", () => onGenUiAction?.({ actionId: `${act}:${item.approvalId}`, payload: { approval: item } }));
      bar.appendChild(btn);
    }
    card.appendChild(bar);
  }
  return card;
}

export function syncInlineApprovals(turn, msg, onGenUiAction) {
  const items = Array.isArray(msg.inlineApprovals) ? msg.inlineApprovals : [];
  let wrap = turn.querySelector?.(".inline-approval-wrap");
  if (items.length === 0) { wrap?.remove?.(); return; }
  if (!wrap) { wrap = el("div", "inline-approval-wrap"); turn.appendChild(wrap); }
  wrap.textContent = "";
  for (const item of items) wrap.appendChild(buildInlineApprovalCard(item, onGenUiAction));
}

export function renderEmptyStage(col, onGenUiAction) {
  const empty = el("section", "chat-empty chat-empty-state");
  empty.appendChild(el("h1", "chat-empty-heading", t("chat.emptyGreeting")));

  const host = state.harnesses.find((h) => h.harnessId === state.selectedHarnessId) || state.harnesses[0];
  let online = false;
  let statusText = t("chat.emptyStatusDisconnected");
  if (host) {
    const ready = getHostAgents(host.harnessId).filter((a) => classifyAgentReadiness(a).isReady);
    const label = cleanLabel(host.displayName) || cleanLabel(host.harnessId) || cleanLabel(host.hostId);
    online = Boolean(label) && (ready.length > 0 || host.status === "online");
    statusText = !label
      ? t("chat.emptyStatusDisconnected")
      : ready.length > 0
        ? t("chat.emptyStatusReady", { host: label, count: ready.length, agents: ready.map((a) => formatProviderLabel(a.provider)).join(", ") })
        : t("chat.emptyStatusNoReadyAgent", { host: label });
  }
  const statusRow = el("p", "chat-empty-status");
  statusRow.append(el("span", `status-dot ${online ? "online" : ""}`.trim()), el("span", "", statusText));
  empty.appendChild(statusRow);

  const starterList = el("div", "starter-list");
  for (const key of STARTER_KEYS) {
    const prompt = t(key);
    const btn = el("button", "starter-item");
    btn.type = "button";
    btn.append(el("span", "", prompt));
    btn.addEventListener("click", () => onGenUiAction?.({ actionId: "chat.starter", payload: { prompt } }));
    starterList.appendChild(btn);
  }
  empty.appendChild(starterList);

  if (!state.demoMode && state.harnesses.length === 0) {
    const links = el("div", "chat-empty-links");
    for (const [act, lbl] of [["app.openPair", "chat.emptyActionPair"], ["app.openDemo", "chat.emptyActionDemo"]]) {
      const btn = el("button", "text-link-btn", t(lbl));
      btn.type = "button";
      btn.addEventListener("click", () => onGenUiAction?.({ actionId: act, payload: null }));
      links.appendChild(btn);
    }
    empty.appendChild(links);
  }
  col.appendChild(empty);
}
