import { getLocalAuthToken, postLocalAuthSession, setLocalAuthToken } from "../api.js";
import { t } from "../i18n/index.js";
import { $, el, state } from "../store.js";
import { createIcon } from "./icons.js";
import { getPendingApprovalCount } from "./workbench.js";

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

function makeRow(label, desc, control, descClass = "settings-row-desc") {
  const row = el("div", "settings-row");
  const copy = el("div", "settings-row-copy");
  copy.append(el("div", "settings-row-label", label), el("div", descClass, desc));
  row.append(copy, control);
  return row;
}

export const isSettingsOpen = () => Boolean($("settings-modal")?.classList?.contains("open"));

export function openSettingsModal(handlers) {
  const modal = $("settings-modal");
  if (!modal) return;
  modal.classList.add("open");
  const search = $("settings-search");
  if (search) search.value = "";
  renderSettingsBody("", handlers);
  setTimeout(() => search?.focus(), 40);
}

export const closeSettingsModal = () => $("settings-modal")?.classList.remove("open");

export function renderSettingsBody(query = "", handlers = {}) {
  const body = $("settings-body");
  if (!body) return;
  body.textContent = "";

  const q = String(query || "").trim().toLowerCase();
  const matches = (keywords) => !q || keywords.toLowerCase().includes(q);
  const pendingCount = getPendingApprovalCount();
  const prefs = state.preferences;

  const makePrefItem = (labelKey, descKey, extraKw, options, activeVal, onSelect) => ({
    keywords: `${t(labelKey)} ${t(descKey)} ${extraKw}`,
    render: () => makeRow(t(labelKey), t(descKey), makeSegmented(options, activeVal, onSelect)),
  });

  const groups = [
    {
      title: t("settings.secAppearance"),
      items: [
        makePrefItem(
          "settings.themeLabel",
          "settings.themeDesc",
          "theme dark light system 主题 深色 浅色 外观",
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
        ),
        makePrefItem(
          "settings.langLabel",
          "settings.langDesc",
          "language locale chinese english i18n 语言 中文 英文",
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
        ),
      ],
    },
    {
      title: t("settings.secOutput"),
      items: [
        makePrefItem(
          "settings.thinkingLabel",
          "settings.thinkingDesc",
          "thinking reasoning collapse hide expand 思考 推理 折叠 隐藏 展开",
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
        ),
        makePrefItem(
          "settings.inspectorLabel",
          "settings.inspectorDesc",
          "workbench inspector sidebar panel 右侧 工作台 侧栏",
          [
            { value: "true", label: t("settings.show") },
            { value: "false", label: t("settings.hide") },
          ],
          String(Boolean(prefs.inspectorVisible)),
          (val) => {
            handlers.onUpdatePreference?.({ inspectorVisible: val === "true" });
            renderSettingsBody(query, handlers);
          },
        ),
      ],
    },
    {
      title: t("settings.secConnection"),
      items: [
        {
          keywords: `${t("settings.endpointLabel")} ${t("settings.statusLabel")} connection channel host endpoint 连接 通道 地址 主机`,
          render: () => {
            const status = el("div", "meta-inline");
            status.append(
              el("span", `status-dot ${state.connOnline ? "online" : ""}`.trim()),
              el("span", "", t(state.connLabelKey || "conn.connecting", state.connLabelParams || undefined)),
            );
            return makeRow(
              t("settings.endpointLabel"),
              typeof location !== "undefined" ? location.origin : "http://127.0.0.1:17421",
              status,
              "mono muted",
            );
          },
        },
        {
          keywords: `${t("settings.tokenLabel")} ${t("settings.tokenDesc")} bearer token auth daemon 令牌 认证`,
          render: () => {
            const hasToken = Boolean(getLocalAuthToken());
            const acts = el("div", "action-bar");
            const input = document.createElement("input");
            input.type = "password";
            input.className = "input";
            input.autocomplete = "off";
            input.placeholder = hasToken ? t("settings.tokenSaved") : t("banner.tokenPlaceholder");
            input.setAttribute("aria-label", t("banner.tokenAria"));
            const applyBtn = el("button", "btn btn-sm", t("banner.tokenSubmit"));
            applyBtn.type = "button";
            applyBtn.addEventListener("click", async () => {
              const val = input.value.trim();
              if (!val) return;
              setLocalAuthToken(val);
              const res = await postLocalAuthSession();
              if (!res.ok && res.status === 401) setLocalAuthToken("");
              await handlers.onAuthRefresh?.();
              renderSettingsBody(query, handlers);
            });
            acts.append(input, applyBtn);
            if (hasToken) {
              const clearBtn = el("button", "btn btn-sm", t("settings.tokenClear"));
              clearBtn.type = "button";
              clearBtn.addEventListener("click", async () => {
                setLocalAuthToken("");
                await handlers.onAuthRefresh?.();
                renderSettingsBody(query, handlers);
              });
              acts.appendChild(clearBtn);
            }
            return makeRow(t("settings.tokenLabel"), t("settings.tokenDesc"), acts);
          },
        },
        {
          keywords: `${t("settings.demoLabel")} ${t("settings.demoDesc")} demo preview pair peer device 演示 配对 设备`,
          render: () => {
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
            return makeRow(t("settings.demoLabel"), t("settings.demoDesc"), acts);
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
            const jumpBtn = el("button", "btn btn-sm", t("settings.pendingCount", { count: pendingCount }));
            jumpBtn.type = "button";
            jumpBtn.addEventListener("click", () => {
              closeSettingsModal();
              handlers.onJumpApprovals?.();
            });
            return makeRow(t("settings.policyLabel"), t("settings.policyDesc"), jumpBtn);
          },
        },
        {
          keywords: `${t("settings.sandboxLabel")} ${t("settings.sandboxDesc")} sandbox isolation preview 安全 沙箱 隔离`,
          render: () => {
            const badge = el("span", "settings-status");
            badge.append(el("span", "status-dot ok"), el("span", "", t("settings.sandboxEnforced")));
            return makeRow(t("settings.sandboxLabel"), t("settings.sandboxDesc"), badge);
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
            advSum.append(createIcon("chevronRight", 13, "ui-icon tech-details-chev"), el("span", "", t("settings.advancedSummary")));
            details.appendChild(advSum);
            const inner = el("div", "tech-details-body");

            inner.appendChild(el("strong", "", t("settings.federateHeading")));
            const mkSel = (id) => {
              const s = document.createElement("select");
              s.className = "select";
              s.id = id;
              for (const h of state.harnesses) {
                const label = h.displayName || h.harnessId || t("composer.noHost");
                const opt = el("option", "", h.channel ? `${label} (${h.channel})` : label);
                opt.value = h.harnessId || "";
                s.appendChild(opt);
              }
              return s;
            };
            const srcSel = mkSel("a2a-source");
            const tgtSel = mkSel("a2a-target");
            if (state.harnesses.length > 1) tgtSel.value = state.harnesses[1].harnessId;
            const promptEl = document.createElement("textarea");
            promptEl.id = "a2a-prompt";
            promptEl.rows = 2;
            promptEl.placeholder = t("settings.federatePlaceholder");
            const runBtn = el("button", "btn btn-sm", t("settings.federateRun"));
            runBtn.type = "button";
            const sseLog = el("div", "sse-log");
            sseLog.id = "a2a-sse-log";
            runBtn.addEventListener("click", () => handlers.onRunFederation?.(srcSel.value, tgtSel.value, promptEl.value.trim()));
            inner.append(
              el("div", "subtle", t("settings.federateSource")),
              srcSel,
              el("div", "subtle", t("settings.federateTarget")),
              tgtSel,
              promptEl,
              runBtn,
              sseLog,
            );

            inner.appendChild(el("strong", "", t("settings.agentCardHeading")));
            const activeHost = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
            if (activeHost?.agentCard) {
              const pre = el("pre", "code-pre");
              pre.textContent = JSON.stringify(activeHost.agentCard, null, 2);
              inner.appendChild(pre);
            } else {
              inner.appendChild(el("div", "muted", t("settings.agentCardEmpty")));
            }

            inner.appendChild(el("strong", "", t("settings.aclHeading")));
            if (state.aclRules.length === 0) {
              inner.appendChild(el("div", "muted", t("settings.aclEmpty")));
            } else {
              for (const r of state.aclRules) {
                inner.appendChild(el("div", "mono subtle", `${r.callerHarnessId} → ${r.targetHarnessId} · ${(r.allowedSkills || []).join(", ")}`));
              }
            }

            details.appendChild(inner);
            return details;
          },
        },
      ],
    },
  ];

  const rowMatches = groups.map((grp) => ({ grp, items: grp.items.filter((it) => matches(it.keywords)) }));
  const anyDirectMatch = rowMatches.some((entry) => entry.items.length > 0);
  const resolvedGroups = anyDirectMatch
    ? rowMatches
    : groups.map((grp) => ({ grp, items: matches(grp.title) ? grp.items : [] }));

  let renderedRows = 0;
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
  if (renderedRows === 0) body.appendChild(el("div", "muted", t("settings.noResults", { query })));
}
