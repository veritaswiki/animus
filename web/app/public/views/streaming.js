/**
 * Paced Semantic Streaming, Smart Sticky Scroll (anti-scroll-hijack),
 * and 3-Layer Progressive Disclosure (Layer 1 Thinking, Layer 2 Grouped Tool Timeline,
 * Layer 3 On-Demand Step Detail).
 */

import { t } from "../i18n/index.js";
import { el, state } from "../store.js";
import { createIcon } from "./icons.js";

const STICKY_THRESHOLD_PX = 48;

function setHidden(node, hidden) {
  if (!node) return;
  if (node.classList) {
    node.classList.toggle("hidden", hidden);
  } else {
    const parts = new Set(String(node.className || "").split(/\s+/).filter(Boolean));
    if (hidden) parts.add("hidden");
    else parts.delete("hidden");
    node.className = Array.from(parts).join(" ");
  }
}

export function formatDurationSec(ms) {
  const val = Math.max(0, Number(ms) || 0);
  if (val < 1000) return `${Math.round(val)}ms`;
  return `${(val / 1000).toFixed(1)}s`;
}

/**
 * Coalesces rapid streaming delta updates to one DOM render per animation frame.
 * Falls back synchronously in headless unit-test environments without requestAnimationFrame.
 */
export function createPacedStreamer(onFlush) {
  let scheduled = false;
  return {
    schedule() {
      if (typeof requestAnimationFrame !== "function") {
        onFlush();
        return;
      }
      if (scheduled) return;
      scheduled = true;
      requestAnimationFrame(() => {
        scheduled = false;
        onFlush();
      });
    },
    flushNow() {
      scheduled = false;
      onFlush();
    },
  };
}

/**
 * Smart Sticky Scroll controller:
 * - Follows incoming streaming output smoothly ONLY while anchored near bottom.
 * - Immediately yields the instant the user scrolls upward and never fights the user.
 * - Reveals the floating "Jump to latest" button with live streaming dot until re-pinned.
 */
export function createSmartStickyScroll(container, jumpBtn, jumpDot) {
  let pinned = true;

  function distanceFromBottom() {
    if (!container || typeof container.clientHeight !== "number") return 0;
    return container.scrollHeight - container.scrollTop - container.clientHeight;
  }

  function updateIndicators() {
    if (container?.setAttribute) {
      container.setAttribute("data-animus-scroll-pinned", String(pinned));
    }
    setHidden(jumpBtn, pinned);
    setHidden(jumpDot, !state.streamingActive);
  }

  function handleUserScroll() {
    if (!container || typeof container.clientHeight !== "number") return;
    const dist = distanceFromBottom();
    pinned = dist <= STICKY_THRESHOLD_PX;
    updateIndicators();
  }

  if (container && typeof container.addEventListener === "function") {
    container.addEventListener("scroll", handleUserScroll, { passive: true });
    container.addEventListener(
      "wheel",
      (ev) => {
        if (ev && ev.deltaY < 0 && distanceFromBottom() > 8) {
          pinned = false;
          updateIndicators();
        }
      },
      { passive: true },
    );
  }

  if (jumpBtn && typeof jumpBtn.addEventListener === "function") {
    jumpBtn.addEventListener("click", () => {
      pinned = true;
      updateIndicators();
      scrollToBottom({ smooth: true });
    });
  }

  function scrollToBottom({ smooth = false } = {}) {
    if (!container) return;
    const prefersReduced =
      typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (smooth && !prefersReduced && typeof container.scrollTo === "function") {
      container.scrollTo({ top: container.scrollHeight, behavior: "smooth" });
    } else {
      container.scrollTop = container.scrollHeight;
    }
  }

  return {
    isPinned: () => pinned,
    onStreamContentUpdated() {
      updateIndicators();
      if (pinned) {
        scrollToBottom({ smooth: false });
        if (typeof requestAnimationFrame === "function") {
          requestAnimationFrame(() => {
            if (pinned) scrollToBottom({ smooth: false });
          });
        }
      }
    },
    resetToTop() {
      pinned = true;
      if (container) container.scrollTop = 0;
      updateIndicators();
      if (typeof requestAnimationFrame === "function") {
        requestAnimationFrame(() => {
          requestAnimationFrame(() => {
            if (pinned && container) {
              container.scrollTop = 0;
              updateIndicators();
            }
          });
        });
      }
    },
    pinAndScroll(opts = {}) {
      pinned = true;
      updateIndicators();
      scrollToBottom(opts);
    },
    setStreaming(active) {
      state.streamingActive = Boolean(active);
      updateIndicators();
    },
  };
}

/**
 * Resolves effective open/hidden state for a Layer-1 Thinking block based on
 * `UiPreferences.thinkingDisplay` (`auto_collapse` | `always_hide` | `always_expand`)
 * and any per-block manual user toggle override.
 */
export function resolveThinkingVisibility(thinking, mode = state.preferences.thinkingDisplay) {
  if (mode === "always_hide") {
    return { visible: false, expanded: false };
  }
  if (thinking.userExpanded !== undefined) {
    return { visible: true, expanded: Boolean(thinking.userExpanded) };
  }
  if (mode === "always_expand") {
    return { visible: true, expanded: true };
  }
  // auto_collapse (default): collapsed quiet line while streaming or summarized; user clicks to inspect
  return { visible: true, expanded: false };
}

function buildThinkingLabel(thinking) {
  const duration = formatDurationSec(thinking.durationMs || thinking.elapsedMs || 0);
  if (thinking.status === "thinking") {
    const head = thinking.phaseLabel
      ? t("thinking.activePhase", { phase: thinking.phaseLabel })
      : t("thinking.active");
    return `${head} · ${duration}`;
  }
  if (thinking.summary) {
    return t("thinking.summaryWithNote", { duration, summary: thinking.summary });
  }
  return t("thinking.summaryDefault", { duration });
}

export function patchThinkingBlock(blockEl, thinking) {
  if (!blockEl || !thinking) return;
  const vis = resolveThinkingVisibility(thinking);
  blockEl.dataset.thinkingState = !vis.visible
    ? "hidden"
    : vis.expanded
      ? "expanded"
      : "collapsed";
  setHidden(blockEl, !vis.visible);
  if (!vis.visible) return;

  const isActive = thinking.status === "thinking";
  blockEl.className = `thinking-block${isActive ? " is-active" : ""}`;

  const toggleBtn = blockEl.querySelector?.(".thinking-toggle");
  const labelEl = blockEl.querySelector?.(".thinking-label");
  const chevSlot = blockEl.querySelector?.(".thinking-chev");
  const bodyEl = blockEl.querySelector?.(".thinking-body");

  if (toggleBtn) {
    toggleBtn.setAttribute("aria-expanded", String(vis.expanded));
    toggleBtn.setAttribute("aria-label", t("thinking.toggleAria"));
  }
  if (labelEl) {
    labelEl.textContent = buildThinkingLabel(thinking);
  }
  if (chevSlot) {
    chevSlot.textContent = "";
    chevSlot.appendChild(createIcon(vis.expanded ? "chevronDown" : "chevronRight", 13));
  }
  if (bodyEl) {
    bodyEl.textContent = thinking.text || thinking.summary || "";
    setHidden(bodyEl, !vis.expanded);
  }
}

export function renderThinkingBlock(thinking) {
  const block = document.createElement("div");
  block.className = "thinking-block";
  block.setAttribute("data-animus-thinking", "true");

  const toggleBtn = document.createElement("button");
  toggleBtn.type = "button";
  toggleBtn.className = "thinking-toggle";
  const chev = document.createElement("span");
  chev.className = "thinking-chev";
  const label = document.createElement("span");
  label.className = "thinking-label tabular";
  toggleBtn.append(chev, label);

  const body = document.createElement("div");
  body.className = "thinking-body";

  toggleBtn.addEventListener("click", () => {
    const current = resolveThinkingVisibility(thinking);
    thinking.userExpanded = !current.expanded;
    patchThinkingBlock(block, thinking);
  });

  block.append(toggleBtn, body);
  patchThinkingBlock(block, thinking);
  return block;
}

export function syncAllThinkingBlocks(root = typeof document !== "undefined" ? document : null) {
  if (!root || typeof root.querySelectorAll !== "function") return;
  for (const node of root.querySelectorAll("[data-animus-thinking='true']")) {
    if (node.__thinkingRef) {
      patchThinkingBlock(node, node.__thinkingRef);
    }
  }
}

function getCategoryIconName(cat) {
  switch (String(cat || "").toLowerCase()) {
    case "read":
      return "read";
    case "edit":
      return "edit";
    case "exec":
      return "exec";
    case "test":
      return "test";
    case "search":
      return "search";
    case "mesh":
      return "mesh";
    default:
      return "spark";
  }
}

function hasStepIssue(group) {
  const steps = Array.isArray(group?.steps) ? group.steps : [];
  const hasFailure =
    group?.status === "failed" || steps.some((s) => s.status === "failed");
  const hasApproval =
    group?.status === "awaiting_approval" ||
    steps.some((s) => s.status === "awaiting_approval");
  return { hasFailure, hasApproval };
}

function buildToolGroupSummary(group) {
  const steps = Array.isArray(group?.steps) ? group.steps : [];
  const done = group.completed_count ?? group.completedCount ?? steps.filter((s) => s.status === "completed").length;
  const total = group.total_count ?? group.totalCount ?? steps.length;
  const label = group.semantic_label || group.semanticLabel || "";
  const { hasFailure, hasApproval } = hasStepIssue(group);

  if (hasFailure || hasApproval) {
    return t("tools.attention", { label: label || `${done}/${total}` });
  }
  if (group.status === "running") {
    const active = steps.find((s) => s.status === "running");
    const suffix = active?.title ? ` · ${active.title}` : "";
    return `${t("tools.running", { done, total })}${suffix}`;
  }
  return t("tools.completed", { label: label || `${done}/${total}` });
}

export function formatTargetPath(raw) {
  const s = String(raw || "");
  if (s.length <= 28) return s;
  const parts = s.split("/").filter(Boolean);
  if (parts.length >= 2) {
    const tail = parts.slice(-2).join("/");
    return tail.length <= 30 ? `…/${tail}` : `…/${parts[parts.length - 1]}`;
  }
  return `…${s.slice(-26)}`;
}

export function appendDiffSummary(parent, rawText) {
  const text = String(rawText || "").trim();
  if (!text) return;
  const m = text.match(/^\+([\d,]+)\s+-([\d,]+)$/);
  if (m) {
    const counts = el("span", "diff-counts tabular");
    counts.append(el("span", "diff-add-num", `+${m[1]}`), el("span", "diff-del-num", `-${m[2]}`));
    parent.appendChild(counts);
    return;
  }
  parent.appendChild(el("span", "", text));
}

function buildToolStepRow(step, groupEl, group, onInspectStep) {
  const row = el(
    "div",
    `tool-step-row${step.status === "failed" ? " is-failed" : step.status === "awaiting_approval" ? " is-attention" : ""}`,
  );
  const stepBtn = el("button", "tool-step-btn");
  stepBtn.type = "button";
  const stepExpanded =
    step.userOpen !== undefined
      ? Boolean(step.userOpen)
      : step.status === "failed" || step.status === "awaiting_approval";
  stepBtn.setAttribute("aria-expanded", String(stepExpanded));

  const main = el("div", "tool-step-main");
  const dotCls =
    step.status === "failed"
      ? "danger"
      : step.status === "awaiting_approval"
        ? "approval"
        : step.status === "running"
          ? "running"
          : "ok";
  main.append(
    el("span", `status-dot ${dotCls}`),
    createIcon(getCategoryIconName(step.category), 13),
    el("span", "tool-step-title", step.title || step.step_id || "action"),
  );

  if (step.target) {
    const tgt = el("span", "tool-step-target", formatTargetPath(step.target));
    tgt.title = step.target;
    main.appendChild(tgt);
  }

  const right = el("div", "tool-step-right tabular");
  const diffTxt = step.diff_summary || step.diffSummary;
  if (diffTxt) appendDiffSummary(right, diffTxt);
  if (step.exit_code !== undefined && step.exit_code !== null && Number(step.exit_code) !== 0) {
    right.appendChild(el("span", "tool-step-exit-err", t("tools.stepExitCode", { code: step.exit_code })));
  }
  right.appendChild(el("span", "", formatDurationSec(step.duration_ms ?? step.durationMs ?? 0)));

  stepBtn.append(main, right);
  stepBtn.addEventListener("click", () => {
    step.userOpen = !stepExpanded;
    patchToolActivityGroup(groupEl, group, onInspectStep);
  });
  row.appendChild(stepBtn);

  if (stepExpanded) {
    const detail = el("div", "tool-step-detail");
    if (step.target) detail.appendChild(el("div", "mono muted", `${t("tools.stepTarget")}: ${step.target}`));
    if (diffTxt) {
      const dLine = el("div", "mono tool-step-diff-line");
      dLine.appendChild(el("span", "", `${t("tools.stepDiff")}: `));
      appendDiffSummary(dLine, diffTxt);
      detail.appendChild(dLine);
    }
    if (onInspectStep) {
      const inspectBtn = el("button", "btn btn-ghost btn-sm", t("tools.stepInspect"));
      inspectBtn.type = "button";
      inspectBtn.addEventListener("click", () => onInspectStep(step, group));
      const bar = el("div", "action-bar");
      bar.appendChild(inspectBtn);
      detail.appendChild(bar);
    }
    row.appendChild(detail);
  }
  return row;
}

export function patchToolActivityGroup(groupEl, group, onInspectStep) {
  if (!groupEl || !group) return;
  const steps = Array.isArray(group.steps) ? group.steps : [];
  const { hasFailure, hasApproval } = hasStepIssue(group);
  const done = group.completed_count ?? group.completedCount ?? steps.filter((s) => s.status === "completed").length;
  const total = group.total_count ?? group.totalCount ?? steps.length;
  const duration = formatDurationSec(group.duration_ms ?? group.durationMs ?? 0);

  // Failures and approval gates stay automatically highlighted and expanded!
  const expanded =
    group.userExpanded !== undefined
      ? Boolean(group.userExpanded)
      : hasFailure || hasApproval;

  groupEl.className = `tool-group${hasFailure ? " has-failure" : hasApproval ? " has-attention" : ""}`;
  groupEl.dataset.groupExpanded = String(expanded);

  const headBtn = groupEl.querySelector?.(".tool-group-head");
  const dotEl = groupEl.querySelector?.(".tool-group-dot");
  const titleEl = groupEl.querySelector?.(".tool-group-title");
  const metaEl = groupEl.querySelector?.(".tool-group-meta");
  const listEl = groupEl.querySelector?.(".tool-steps-list");

  if (headBtn) {
    headBtn.setAttribute("aria-expanded", String(expanded));
    headBtn.setAttribute("aria-label", t("tools.toggleAria"));
  }
  if (dotEl) {
    dotEl.className = `status-dot tool-group-dot ${
      hasFailure
        ? "danger"
        : hasApproval
          ? "approval"
          : group.status === "running"
            ? "running"
            : "ok"
    }`;
  }
  if (titleEl) titleEl.textContent = buildToolGroupSummary(group);
  if (metaEl) {
    metaEl.textContent = "";
    metaEl.append(
      el("span", "tabular", `${done}/${total}`),
      el("span", "tabular", duration),
      createIcon(expanded ? "chevronDown" : "chevronRight", 13),
    );
  }

  if (listEl) {
    setHidden(listEl, !expanded);
    if (!expanded) return;
    listEl.textContent = "";

    const shouldPinFailures = steps.length > 8 && (hasFailure || hasApproval);
    if (shouldPinFailures) {
      const attentionSteps = steps.filter(
        (s) => s.status === "failed" || s.status === "awaiting_approval" || s.status === "running",
      );
      const passedSteps = steps.filter((s) => !attentionSteps.includes(s));

      for (const step of attentionSteps) {
        listEl.appendChild(buildToolStepRow(step, groupEl, group, onInspectStep));
      }
      if (passedSteps.length > 0) {
        const foldBtn = el("button", "tool-steps-fold-btn");
        foldBtn.type = "button";
        foldBtn.append(
          createIcon(group.showAllSteps ? "chevronDown" : "chevronRight", 13),
          el(
            "span",
            "",
            group.showAllSteps
              ? t("tools.hidePassedSteps")
              : t("tools.showPassedSteps", { count: passedSteps.length }),
          ),
        );
        foldBtn.addEventListener("click", () => {
          group.showAllSteps = !group.showAllSteps;
          patchToolActivityGroup(groupEl, group, onInspectStep);
        });
        listEl.appendChild(foldBtn);
        if (group.showAllSteps) {
          for (const step of passedSteps) {
            listEl.appendChild(buildToolStepRow(step, groupEl, group, onInspectStep));
          }
        }
      }
      return;
    }

    for (const step of steps) {
      listEl.appendChild(buildToolStepRow(step, groupEl, group, onInspectStep));
    }
  }
}

export function renderToolActivityGroup(group, onInspectStep) {
  const wrap = el("div", "tool-group");
  wrap.setAttribute("data-animus-tool-group", String(group.group_id || group.groupId || "default"));

  const headBtn = el("button", "tool-group-head");
  headBtn.type = "button";
  const left = el("div", "tool-group-left");
  left.append(el("span", "status-dot tool-group-dot"), el("span", "tool-group-title"));
  headBtn.append(left, el("div", "tool-group-meta"));

  const list = el("div", "tool-steps-list");
  headBtn.addEventListener("click", () => {
    const cur = wrap.dataset.groupExpanded === "true";
    group.userExpanded = !cur;
    patchToolActivityGroup(wrap, group, onInspectStep);
  });

  wrap.append(headBtn, list);
  patchToolActivityGroup(wrap, group, onInspectStep);
  return wrap;
}
