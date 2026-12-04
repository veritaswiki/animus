/**
 * Independent slide-over Artifact Preview Drawer (Tier 2 isolated previews, code, cards).
 * Uses transform/opacity transitions with exit-content caching to eliminate close flash.
 */

import { disposeTier2WidgetsIn, renderCardSchema, renderTier2Widget } from "../genui.js";
import { t } from "../i18n/index.js";
import { $ } from "../store.js";
import { copyTextWithFallback } from "./feedback.js";
import { createIcon } from "./icons.js";

let currentArtifact = null;
let closeTimer = null;

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

export function isArtifactDrawerOpen() {
  return Boolean($("artifact-drawer")?.classList?.contains("open"));
}

export function closeArtifactDrawer() {
  const drawer = $("artifact-drawer");
  const body = $("artifact-drawer-body");
  if (!drawer) return;
  drawer.classList?.remove("open");
  $("drawer-backdrop")?.classList?.remove("open");

  if (closeTimer) clearTimeout(closeTimer);
  // Keep rendered content visible through the 180ms slide-out transition (zero flash), then dispose.
  closeTimer = setTimeout(() => {
    if (!drawer.classList?.contains("open") && body) {
      disposeTier2WidgetsIn(body);
      body.textContent = "";
      currentArtifact = null;
    }
  }, 210);
}

export function openArtifactDrawer(payload, onAction) {
  const drawer = $("artifact-drawer");
  const titleEl = $("artifact-drawer-title");
  const badgeEl = $("artifact-drawer-badge");
  const body = $("artifact-drawer-body");
  if (!drawer || !body || !payload) return;

  if (closeTimer) {
    clearTimeout(closeTimer);
    closeTimer = null;
  }

  currentArtifact = payload;
  disposeTier2WidgetsIn(body);
  body.textContent = "";
  if (badgeEl) {
    badgeEl.textContent = "";
    badgeEl.classList?.add("hidden");
  }

  if (payload.kind === "widget" && payload.widget) {
    if (titleEl) titleEl.textContent = payload.widget.title || t("artifact.title");
    if (badgeEl) {
      badgeEl.append(createIcon("shield", 13), el("span", "", t("artifact.isolatedBadge")));
      badgeEl.classList?.remove("hidden");
    }
    body.appendChild(renderTier2Widget(payload.widget, onAction, { inDrawer: true }));

    const details = el("details", "tech-details");
    const summary = el("summary", "");
    summary.append(
      createIcon("chevronRight", 13, "ui-icon tech-details-chev"),
      createIcon("shield", 13),
      el("span", "", t("artifact.detailsToggle")),
    );
    details.appendChild(summary);
    const dBody = el("div", "tech-details-body");
    dBody.appendChild(el("div", "muted", t("artifact.detailsBody")));
    if (payload.widget.summary) {
      dBody.appendChild(el("div", "mono subtle", payload.widget.summary));
    }
    details.appendChild(dBody);
    body.appendChild(details);
  } else if (payload.kind === "card" && payload.card) {
    if (titleEl) titleEl.textContent = payload.card.title || t("artifact.title");
    body.appendChild(renderCardSchema(payload.card, onAction));
  } else {
    const label = payload.title || payload.language || t("artifact.title");
    if (titleEl) titleEl.textContent = label;
    const box = el("div", "code-block");
    const head = el("div", "code-head");
    head.appendChild(el("span", "truncate", payload.language || "code"));
    const copyBtn = el("button", "code-head-btn", t("chat.copy"));
    copyBtn.type = "button";
    const pre = el("pre", "code-pre");
    const codeEl = el("code", "", payload.code || "");
    pre.appendChild(codeEl);
    copyBtn.addEventListener("click", async () => {
      const outcome = await copyTextWithFallback(payload.code || "", codeEl);
      if (outcome === "empty") return;
      copyBtn.textContent = outcome === "copied" ? t("chat.copied") : t("chat.copyManual");
      setTimeout(() => {
        copyBtn.textContent = t("chat.copy");
      }, 1500);
    });
    head.appendChild(copyBtn);
    box.append(head, pre);
    body.appendChild(box);
  }

  drawer.classList?.add("open");
  $("drawer-backdrop")?.classList?.add("open");
}

export function refreshArtifactDrawerLocale(onAction) {
  if (currentArtifact && isArtifactDrawerOpen()) {
    openArtifactDrawer(currentArtifact, onAction);
  }
}
