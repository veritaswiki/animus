/**
 * Restrained Searchable Settings Center (`⌘,` + Left Sidebar Bottom Gear).
 *
 * 5 clear sections:
 * 1. Appearance & Language (System/Dark/Light, System/简体中文/English)
 * 2. Output & Thinking Display (auto_collapse / always_hide / always_expand, Workbench visibility)
 * 3. Connection & Channel (Endpoint, live status, Demo switch, Pair device)
 * 4. Security & Approvals (Policy summary, isolated preview status, pending count)
 * 5. Advanced (collapsed by default — technical diagnostics, AgentCard, ACL, cross-host delegation)
 */

import { t } from "../i18n/index.js";
import { $, state } from "../store.js";
import { createIcon } from "./icons.js";
import { getPendingApprovalCount } from "./workbench.js";

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function makeSegmented(options, activeValue, onSelect) {
  const seg = el("div", "dock-seg");
  seg.setAttribute("role", "radiogroup");
  for (const opt of options) {
    const btn = el("button", `dock-seg-btn${activeValue === opt.value ? " active" : ""}`, opt.label);
    btn.type = "button";
    btn.setAttribute("role", "radio");
    btn.setAttribute("aria-checked", String(activeValue === opt.value));
    btn.addEventListener("click", () => onSelect(opt.value));
    seg.appendChild(btn);
  }
  return seg;
}

export function isSettingsOpen() {
  return Boolean($("settings-modal")?.classList?.contains("open"));
}

export function openSettingsModal(handlers) {
  const modal = $("settings-modal");
  if (!modal) return;
  modal.classList.add("open");
  const search = $("settings-search");
  if (search) search.value = "";
  renderSettingsBody("", handlers);
  setTimeout(() => search?.focus(), 40);
}

export function closeSettingsModal() {
  $("settings-modal")?.classList.remove("open");
}

export function renderSettingsBody(query = "", handlers = {}) {
  const body = $("settings-body");
  if (!body) return;
  body.textContent = "";

  const q = String(query || "").trim().toLowerCase();
  const matches = (keywords) => {
    if (!q) return true;
    return keywords.toLowerCase().includes(q);
  };

  const pendingCount = getPendingApprovalCount();
  const prefs = state.preferences;
  let renderedRows = 0;

  const groups = [
    {
      title: t("settings.secAppearance"),
      items: [
        {
          keywords: `${t("settings.themeLabel")} ${t("settings.themeDesc")} theme dark light system 主题 深色 浅色 外观`,
          render: () => {
            const row = el("div", "settings-row");
            const copy = el("div", "settings-row-copy");
            copy.append(
              el("div", "settings-row-label", t("settings.themeLabel")),
              el("div", "settings-row-desc", t("settings.themeDesc")),
            );
            const seg = makeSegmented(
              [
                { value: "system", label: t("settings.themeSystem") },
                { value: "dark", label: t("settings.themeDark") },
                { value: "light", label: t("settings.themeLight") },
              ],
              prefs.theme,
              (val) => {
                handlers.onUpdatePreference?.({ theme: val });
                renderSettingsBody(query, handlers);
              },
            );
            row.append(copy, seg);
            return row;
          },
        },
        {
          keywords: `${t("settings.langLabel")} ${t("settings.langDesc")} language locale chinese english i18n 语言 中文 英文`,
          render: () => {
            const row = el("div", "settings-row");
            const copy = el("div", "settings-row-copy");
            copy.append(
              el("div", "settings-row-label", t("settings.langLabel")),
              el("div", "settings-row-desc", t("settings.langDesc")),
            );
            const seg = makeSegmented(
              [
                { value: "system", label: t("settings.langSystem") },
                { value: "zh-CN", label: t("settings.langZh") },
                { value: "en", label: t("settings.langEn") },
              ],
              prefs.language,
              async (val) => {
                await handlers.onUpdatePreference?.({ language: val });
                renderSettingsBody($("settings-search")?.value || "", handlers);
              },
            );
            row.append(copy, seg);
            return row;
          },
        },
      ],
    },
    {
      title: t("settings.secOutput"),
      items: [
        {
          keywords: `${t("settings.thinkingLabel")} ${t("settings.thinkingDesc")} thinking reasoning collapse hide expand 思考 推理 折叠 隐藏 展开`,
          render: () => {
            const row = el("div", "settings-row");
            const copy = el("div", "settings-row-copy");
            copy.append(
              el("div", "settings-row-label", t("settings.thinkingLabel")),
              el("div", "settings-row-desc", t("settings.thinkingDesc")),
            );
            const seg = makeSegmented(
              [
                { value: "auto_collapse", label: t("settings.thinkingAuto") },
                { value: "always_hide", label: t("settings.thinkingHide") },
                { value: "always_expand", label: t("settings.thinkingExpand") },
              ],
              prefs.thinkingDisplay,
              (val) => {
                handlers.onUpdatePreference?.({ thinkingDisplay: val });
                renderSettingsBody(query, handlers);
              },
            );
            row.append(copy, seg);
            return row;
          },
        },
        {
          keywords: `${t("settings.inspectorLabel")} ${t("settings.inspectorDesc")} workbench inspector sidebar panel 右侧 工作台 侧栏`,
          render: () => {
            const row = el("div", "settings-row");
            const copy = el("div", "settings-row-copy");
            copy.append(
              el("div", "settings-row-label", t("settings.inspectorLabel")),
              el("div", "settings-row-desc", t("settings.inspectorDesc")),
            );
            const seg = makeSegmented(
              [
                { value: "true", label: t("settings.show") },
                { value: "false", label: t("settings.hide") },
              ],
              String(Boolean(prefs.inspectorVisible)),
              (val) => {
                handlers.onUpdatePreference?.({ inspectorVisible: val === "true" });
                renderSettingsBody(query, handlers);
              },
            );
            row.append(copy, seg);
            return row;
          },
        },
      ],
    },
    {
      title: t("settings.secConnection"),
      items: [
        {
          keywords: `${t("settings.endpointLabel")} ${t("settings.statusLabel")} connection channel host endpoint 连接 通道 地址 主机`,
          render: () => {
            const row = el("div", "settings-row");
            const copy = el("div", "settings-row-copy");
            copy.append(
              el("div", "settings-row-label", t("settings.endpointLabel")),
              el("div", "mono muted", typeof location !== "undefined" ? location.origin : "https://app.example.com"),
            );
            const status = el("div", "meta-inline");
            status.appendChild(el("span", `status-dot ${state.connOnline ? "online" : ""}`.trim()));
            status.appendChild(
              el("span", "", t(state.connLabelKey || "conn.connecting", state.connLabelParams || undefined)),
            );
            row.append(copy, status);
            return row;
          },
        },
        {
          keywords: `${t("settings.demoLabel")} ${t("settings.demoDesc")} demo preview pair device 演示 配对 设备`,
          render: () => {
            const row = el("div", "settings-row");
            const copy = el("div", "settings-row-copy");
            copy.append(
              el("div", "settings-row-label", t("settings.demoLabel")),
              el("div", "settings-row-desc", t("settings.demoDesc")),
            );
            const acts = el("div", "action-bar");
            const demoBtn = el(
              "button",
              `btn btn-sm${state.demoMode ? " btn-active" : ""}`,
              state.demoMode ? t("nav.demoExit") : t("nav.demoStart"),
            );
            demoBtn.type = "button";
            demoBtn.addEventListener("click", async () => {
              await handlers.onToggleDemo?.();
              renderSettingsBody(query, handlers);
            });
            const pairBtn = el("button", "btn btn-sm", t("settings.pairBtn"));
            pairBtn.type = "button";
            pairBtn.addEventListener("click", () => {
              closeSettingsModal();
              handlers.onOpenPair?.();
            });
            acts.append(demoBtn, pairBtn);
            row.append(copy, acts);
            return row;
          },
        },
      ],
    },
    {
      title: t("settings.secSecurity"),
      items: [
        {
          keywords: `${t("settings.policyLabel")} ${t("settings.policyDesc")} security approval guarded 安全 审批 策略`,
          render: () => {
            const r1 = el("div", "settings-row");
            const c1 = el("div", "settings-row-copy");
            c1.append(
              el("div", "settings-row-label", t("settings.policyLabel")),
              el("div", "settings-row-desc", t("settings.policyDesc")),
            );
            const jumpBtn = el(
              "button",
              "btn btn-sm",
              t("settings.pendingCount", { count: pendingCount }),
            );
            jumpBtn.type = "button";
            jumpBtn.addEventListener("click", () => {
              closeSettingsModal();
              handlers.onJumpApprovals?.();
            });
            r1.append(c1, jumpBtn);
            return r1;
          },
        },
        {
          keywords: `${t("settings.sandboxLabel")} ${t("settings.sandboxDesc")} sandbox isolation preview 安全 沙箱 隔离`,
          render: () => {
            const r2 = el("div", "settings-row");
            const c2 = el("div", "settings-row-copy");
            c2.append(
              el("div", "settings-row-label", t("settings.sandboxLabel")),
              el("div", "settings-row-desc", t("settings.sandboxDesc")),
            );
            const badge = el("span", "settings-status");
            badge.append(
              el("span", "status-dot ok"),
              el("span", "", t("settings.sandboxEnforced")),
            );
            r2.append(c2, badge);
            return r2;
          },
        },
      ],
    },
    {
      title: t("settings.secAdvanced"),
      items: [
        {
          keywords: `${t("settings.advancedSummary")} ${t("settings.agentCardHeading")} ${t("settings.aclHeading")} ${t("settings.federateHeading")} advanced a2a acl agentcard federate 高级 技术 委托 权限`,
          render: () => {
            const details = el("details", "tech-details");
            if (q) details.open = true;
            const advSum = el("summary", "");
            advSum.append(
              createIcon("chevronRight", 13, "ui-icon tech-details-chev"),
              el("span", "", t("settings.advancedSummary")),
            );
            details.appendChild(advSum);
            const inner = el("div", "tech-details-body");

            // Cross-host delegation tester
            inner.appendChild(el("strong", "", t("settings.federateHeading")));
            const srcSel = document.createElement("select");
            srcSel.className = "select";
            srcSel.id = "a2a-source";
            const tgtSel = document.createElement("select");
            tgtSel.className = "select";
            tgtSel.id = "a2a-target";
            for (const h of state.harnesses) {
              const o1 = el("option", "", `${h.harnessId} (${h.channel})`);
              o1.value = h.harnessId;
              const o2 = el("option", "", `${h.harnessId} (${h.channel})`);
              o2.value = h.harnessId;
              srcSel.appendChild(o1);
              tgtSel.appendChild(o2);
            }
            if (state.harnesses.length > 1) tgtSel.value = state.harnesses[1].harnessId;
            const promptEl = document.createElement("textarea");
            promptEl.id = "a2a-prompt";
            promptEl.rows = 2;
            promptEl.placeholder = t("settings.federatePlaceholder");
            const runBtn = el("button", "btn btn-sm", t("settings.federateRun"));
            runBtn.type = "button";
            const sseLog = el("div", "sse-log");
            sseLog.id = "a2a-sse-log";
            runBtn.addEventListener("click", () =>
              handlers.onRunFederation?.(srcSel.value, tgtSel.value, promptEl.value.trim()),
            );
            inner.append(
              el("div", "subtle", t("settings.federateSource")),
              srcSel,
              el("div", "subtle", t("settings.federateTarget")),
              tgtSel,
              promptEl,
              runBtn,
              sseLog,
            );

            // Capability Manifest
            inner.appendChild(el("strong", "", t("settings.agentCardHeading")));
            const activeHost = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
            if (activeHost?.agentCard) {
              const pre = el("pre", "code-pre");
              pre.textContent = JSON.stringify(activeHost.agentCard, null, 2);
              inner.appendChild(pre);
            } else {
              inner.appendChild(el("div", "muted", t("settings.agentCardEmpty")));
            }

            // Cross-host ACL list
            inner.appendChild(el("strong", "", t("settings.aclHeading")));
            if (state.aclRules.length === 0) {
              inner.appendChild(el("div", "muted", t("settings.aclEmpty")));
            } else {
              for (const r of state.aclRules) {
                inner.appendChild(
                  el(
                    "div",
                    "mono subtle",
                    `${r.callerHarnessId} → ${r.targetHarnessId} · ${(r.allowedSkills || []).join(", ")}`,
                  ),
                );
              }
            }

            details.appendChild(inner);
            return details;
          },
        },
      ],
    },
  ];

  const rowMatches = groups.map((grp) => ({
    grp,
    items: grp.items.filter((it) => matches(it.keywords)),
  }));
  const anyDirectMatch = rowMatches.some((entry) => entry.items.length > 0);
  const resolvedGroups = anyDirectMatch
    ? rowMatches
    : groups.map((grp) => ({
        grp,
        items: matches(grp.title) ? grp.items : [],
      }));

  for (const { grp, items: visibleItems } of resolvedGroups) {
    if (visibleItems.length === 0) continue;
    const sec = el("section", "settings-group");
    sec.appendChild(el("h3", "settings-group-title", grp.title));
    for (const it of visibleItems) {
      sec.appendChild(it.render());
      renderedRows += 1;
    }
    body.appendChild(sec);
  }

  if (renderedRows === 0) {
    body.appendChild(el("div", "muted", t("settings.noResults", { query })));
  }
}
