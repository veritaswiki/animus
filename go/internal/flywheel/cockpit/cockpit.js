(function () {
  "use strict";

  var DICT = {
    zh: {
      t: "Animus 飞轮主控台", tag: "HARNESS — CLI / TUI / WEB", lang: "EN",
      light: "浅色", dark: "深色", admit: "准入任务", close: "关闭", cancel: "取消", submit: "提交准入",
      hTasks: "运行任务与写域互斥锁", hAppr: "红灯审批与去重告警", hEvt: "实时事件流 EventLog",
      dTitle: "准入新任务", lId: "任务 ID", lRepo: "目标仓库", lOwner: "单写者 Owner",
      lDom: "写域路径（逗号分隔）", lTok: "写操作令牌（未配置可留空）",
      sse: { connecting: "连接中", connected: "实时流在线", polling: "轮询模式", reconnecting: "重连中" },
      owner: "主控 ", slots: "槽位 ", queued: "排队 ", circuit: "熔断 ", unassigned: "未指定",
      rings: ["", "控制面与队列", "执行器池", "验真与黑板", "合规与红灯审批"],
      st: { healthy: "健康", degraded: "降级", halted: "熔断", unconfigured: "未配置", closed: "闭合", open: "断开", half_open: "半开", warning: "告警", p1_alert: "P1 告警", p2_warn: "P2 提示", p0_block: "P0 阻断" },
      kpi: ["日志序号", "事件总数", "活跃写锁", "去重告警", "验真合流率", "窗口配额", "旧态桥接"],
      on: "在线", off: "未配置",
      cols: ["任务 ID", "仓库", "状态", "单写者", "写域路径", "序号"],
      mTasks: " 任务 / ", mLocks: " 写锁", mPend: " 待处理", mEvts: " 条", mHits: " 次",
      eTasks: "EventLog 暂无已准入任务。", eAppr: "暂无待审批红灯或合规告警。", eEvt: "暂无 EventLog 记录。",
      approve: "批准合流", reject: "驳回", cApprove: "确认批准", cReject: "确认驳回",
      wait: "等待人工决策", okAdmit: "已准入任务 ", errRef: "刷新总览失败：", errApp: "审批失败：", errReq: "提交失败："
    },
    en: {
      t: "Animus Flywheel Cockpit", tag: "HARNESS — CLI / TUI / WEB", lang: "中文",
      light: "Light", dark: "Dark", admit: "Admit Task", close: "Close", cancel: "Cancel", submit: "Admit",
      hTasks: "Active Tasks & Write-Domain Locks", hAppr: "Red-Light Approvals & Alerts", hEvt: "Live EventLog Stream",
      dTitle: "Admit Task", lId: "Task ID", lRepo: "Repository", lOwner: "Single-Writer Owner",
      lDom: "Write Domains (comma-separated)", lTok: "Bearer Token (optional)",
      sse: { connecting: "Connecting", connected: "Live SSE", polling: "Polling", reconnecting: "Reconnecting" },
      owner: "Owner ", slots: "Slots ", queued: "Queued ", circuit: "Circuit ", unassigned: "unassigned",
      rings: ["", "Control Plane & Queue", "Executor Pool", "Verification & Blackboard", "Compliance & Approvals"],
      st: { healthy: "Healthy", degraded: "Degraded", halted: "Halted", unconfigured: "Unconfigured", closed: "Closed", open: "Open", half_open: "Half-Open", warning: "Warning", p1_alert: "P1 Alert", p2_warn: "P2 Warn", p0_block: "P0 Block" },
      kpi: ["Log Seq", "Events", "Write Locks", "Alerts", "Verified Rate", "Window Quota", "Legacy Bridge"],
      on: "Active", off: "Off",
      cols: ["Task ID", "Repo", "State", "Owner", "Write Domains", "Seq"],
      mTasks: " tasks / ", mLocks: " locks", mPend: " pending", mEvts: " events", mHits: " hits",
      eTasks: "No tasks admitted in the EventLog yet.", eAppr: "No pending red-light approvals or alerts.", eEvt: "No EventLog entries recorded yet.",
      approve: "Approve", reject: "Reject", cApprove: "Confirm Approve", cReject: "Confirm Reject",
      wait: "Awaiting decision", okAdmit: "Admitted ", errRef: "Overview refresh failed: ", errApp: "Approval failed: ", errReq: "Request failed: "
    }
  };

  var state = { lang: "zh", sse: "connecting", overview: null, armedKey: "", armedAct: "", token: "" };
  var toastTimer = 0;

  function $(id) { return document.getElementById(id); }
  function tr() { return DICT[state.lang] || DICT.zh; }
  function stLabel(v) { var k = String(v || "").toLowerCase(); return tr().st[k] || (v ? String(v) : "—"); }

  function el(tag, cls, txt) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (txt !== undefined && txt !== null) n.textContent = String(txt);
    return n;
  }

  function dotCls(s) {
    switch (String(s || "").toLowerCase()) {
      case "healthy": case "connected": case "ok": case "closed": return "dot dot-healthy";
      case "degraded": case "half_open": case "warning": case "p1_alert": case "p2_warn": return "dot dot-degraded";
      case "halted": case "open": case "critical": case "error": case "disconnected": case "p0_block": return "dot dot-halted";
      default: return "dot dot-unconfigured";
    }
  }

  function showToast(msg) {
    var t = $("toast");
    t.textContent = msg;
    t.classList.remove("hidden");
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(function () { t.classList.add("hidden"); }, 3600);
  }

  function curTheme() {
    var a = document.documentElement.getAttribute("data-theme");
    if (a === "light" || a === "dark") return a;
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }

  function syncStatic() {
    var d = tr();
    document.documentElement.lang = state.lang === "zh" ? "zh-CN" : "en";
    document.title = d.t;
    var map = {
      "brand-title": d.t, "harness-tag": d.tag, "lang-toggle": d.lang,
      "theme-toggle": curTheme() === "dark" ? d.light : d.dark, "admit-open": d.admit,
      "tasks-heading": d.hTasks, "approvals-heading": d.hAppr, "events-heading": d.hEvt,
      "admit-title": d.dTitle, "admit-close": d.close, "admit-cancel": d.cancel, "admit-submit": d.submit,
      "lbl-task-id": d.lId, "lbl-repo": d.lRepo, "lbl-owner": d.lOwner, "lbl-domains": d.lDom, "lbl-token": d.lTok
    };
    for (var id in map) { $(id).textContent = map[id]; }
    $("sse-dot").className = dotCls(state.sse === "connected" ? "connected" : state.sse === "connecting" ? "unconfigured" : "degraded");
    $("sse-label").textContent = d.sse[state.sse] || d.sse.connecting;
  }

  function setDrawer(open) {
    $("admit-drawer").classList.toggle("hidden", !open);
    $("drawer-backdrop").classList.toggle("hidden", !open);
    $("admit-open").setAttribute("aria-expanded", open ? "true" : "false");
    if (open) {
      $("admit-feedback").classList.add("hidden");
      $("input-task-id").focus();
    }
  }

  function renderOverview(data) {
    state.overview = data;
    var d = tr(), ex = data.executor || {}, m = data.metrics || {};
    $("owner-meta").textContent = d.owner + (ex.owner || d.unassigned);
    $("executor-meta").textContent = d.slots + (ex.activeCount || 0) + "/" + (ex.maxSlots || 0) + "  " + d.queued + (ex.queuedCount || 0);
    $("circuit-meta").textContent = d.circuit + stLabel(ex.circuitState || "unconfigured");
    renderRings(Array.isArray(data.rings) ? data.rings : [], m, ex);
    renderKpis(m, ex);
    renderTasks(Array.isArray(data.tasks) ? data.tasks : [], Array.isArray(data.writeLocks) ? data.writeLocks : []);
    renderApprovals(Array.isArray(data.approvals) ? data.approvals : []);
    renderEvents(Array.isArray(data.recentEvents) ? data.recentEvents : []);
  }

  function formatRingDetail(r, m, ex) {
    if (state.lang === "zh") {
      if (r.ring === 1) return m.legacyConfigured ? ("前沿待发 " + (ex.queuedCount || 0) + " / 活跃写锁 " + (m.activeWriteLocks || 0)) : ("运行任务 " + (m.activeTasks || 0) + " / 写锁 " + (m.activeWriteLocks || 0));
      if (r.ring === 2) return "运行 " + (ex.activeCount || 0) + "/" + (ex.maxSlots || 0) + " / 排队 " + (ex.queuedCount || 0) + " / " + stLabel(ex.circuitState || "unconfigured");
      if (r.ring === 3) return "验真率 " + Number(m.verifiedLandingRate || 0).toFixed(1) + "% / 事件 " + (m.eventCount || 0);
      if (r.ring === 4) return "去重告警 " + (m.deduplicatedAlerts || 0) + " / 待审批 " + (m.pendingApprovals || 0);
    }
    return String(r.detail || "—").replace(/\s*·\s*/g, " / ");
  }

  function renderRings(rings, m, ex) {
    var d = tr(), frag = document.createDocumentFragment();
    for (var i = 0; i < rings.length; i++) {
      var r = rings[i], item = el("div", "ring-item"), head = el("div", "ring-head"), left = el("div", "ring-left");
      item.setAttribute("data-status", String(r.status || "unconfigured").toLowerCase());
      left.appendChild(el("span", dotCls(r.status)));
      left.appendChild(el("span", "ring-code", "R" + r.ring));
      left.appendChild(el("span", "ring-name", d.rings[r.ring] || r.name || ""));
      head.appendChild(left);
      head.appendChild(el("span", "ring-state", stLabel(r.status || "unconfigured")));
      item.appendChild(head);
      item.appendChild(el("div", "ring-detail", formatRingDetail(r, m, ex)));
      frag.appendChild(item);
    }
    $("rings-strip").replaceChildren(frag);
  }

  function renderKpis(m, ex) {
    var d = tr(), vals = [
      "#" + (m.lastSeq || 0), String(m.eventCount || 0), String(m.activeWriteLocks || 0),
      String(m.deduplicatedAlerts || 0), Number(m.verifiedLandingRate || 0).toFixed(1) + "%",
      (ex.windowUsed || 0) + "/" + (ex.windowBudget || 0), m.legacyConfigured ? d.on : d.off
    ];
    var frag = document.createDocumentFragment();
    for (var i = 0; i < vals.length; i++) {
      var c = el("div", "kpi-cell");
      c.appendChild(el("span", "kpi-label", d.kpi[i]));
      c.appendChild(el("span", "kpi-value", vals[i]));
      frag.appendChild(c);
    }
    $("metrics-strip").replaceChildren(frag);
  }

  function renderTasks(tasks, locks) {
    var d = tr();
    $("tasks-meta").textContent = tasks.length + d.mTasks + locks.length + d.mLocks;
    if (!tasks.length) { $("tasks-container").replaceChildren(el("div", "empty-state", d.eTasks)); return; }
    var lkMap = {};
    for (var l = 0; l < locks.length; l++) {
      lkMap[locks[l].repo + "::" + locks[l].taskId] = Array.isArray(locks[l].prefixes) ? locks[l].prefixes.join(", ") : "";
    }
    var tbl = el("table", "data-table"), thead = document.createElement("thead"), hr = document.createElement("tr"), tbody = document.createElement("tbody");
    for (var h = 0; h < d.cols.length; h++) hr.appendChild(el("th", "", d.cols[h]));
    thead.appendChild(hr); tbl.appendChild(thead);
    for (var i = 0; i < tasks.length; i++) {
      var t = tasks[i], row = document.createElement("tr");
      var dom = lkMap[t.repo + "::" + t.taskId] || (Array.isArray(t.writeDomains) && t.writeDomains.length ? t.writeDomains.join(", ") : "—");
      var cells = [[t.taskId || "", "mono", true], [t.repo || "", "", true], [t.state || "", "", false], [t.owner || "—", "", true], [dom, "mono", true], [String(t.lastSeq || 0), "mono", false]];
      for (var c = 0; c < cells.length; c++) {
        var td = el("td", cells[c][1]);
        td.setAttribute("data-label", d.cols[c]);
        if (cells[c][2]) td.appendChild(el("span", "truncate", cells[c][0])); else td.textContent = cells[c][0];
        row.appendChild(td);
      }
      tbody.appendChild(row);
    }
    tbl.appendChild(tbody);
    $("tasks-container").replaceChildren(tbl);
  }

  function renderApprovals(list) {
    var d = tr();
    $("approvals-meta").textContent = list.length + d.mPend;
    if (!list.length) { $("approvals-container").replaceChildren(el("div", "empty-state", d.eAppr)); return; }
    var frag = document.createDocumentFragment();
    for (var i = 0; i < list.length; i++) {
      var it = list[i], row = el("div", "list-row"), head = el("div", "row-head"), tb = el("span", "ring-left");
      tb.appendChild(el("span", dotCls(it.severity || it.state)));
      tb.appendChild(el("span", "row-title", it.title || it.taskId || it.id || "item"));
      head.appendChild(tb);
      head.appendChild(el("span", "panel-meta", (it.count || 1) + d.mHits));
      row.appendChild(head);
      var tags = el("div", "row-tags");
      if (it.repo) tags.appendChild(el("span", "", it.repo));
      tags.appendChild(el("span", "", stLabel(it.state || it.severity || "warning")));
      tags.appendChild(el("span", "", it.source || "live"));
      row.appendChild(tags);
      row.appendChild(el("div", "row-sub", it.reason || d.wait));
      if (it.actionable && it.taskId) {
        var acts = el("div", "row-actions"), key = it.id || it.taskId;
        if (state.armedKey === key) {
          var cb = el("button", state.armedAct === "reject" ? "btn btn-danger" : "btn btn-primary", state.armedAct === "reject" ? d.cReject : d.cApprove);
          cb.type = "button";
          cb.addEventListener("click", (function (tid, act) { return function () { postApprove(tid, act); }; })(it.taskId, state.armedAct));
          var xb = el("button", "btn btn-secondary", d.cancel);
          xb.type = "button";
          xb.addEventListener("click", function () { state.armedKey = ""; state.armedAct = ""; renderApprovals(state.overview ? state.overview.approvals || [] : []); });
          acts.appendChild(cb); acts.appendChild(xb);
        } else {
          var ab = el("button", "btn btn-primary", d.approve), rb = el("button", "btn btn-danger", d.reject);
          ab.type = "button"; rb.type = "button";
          ab.addEventListener("click", (function (k) { return function () { state.armedKey = k; state.armedAct = "approve"; renderApprovals(state.overview ? state.overview.approvals || [] : []); }; })(key));
          rb.addEventListener("click", (function (k) { return function () { state.armedKey = k; state.armedAct = "reject"; renderApprovals(state.overview ? state.overview.approvals || [] : []); }; })(key));
          acts.appendChild(ab); acts.appendChild(rb);
        }
        row.appendChild(acts);
      }
      frag.appendChild(row);
    }
    $("approvals-container").replaceChildren(frag);
  }

  function renderEvents(evts) {
    var d = tr();
    $("events-meta").textContent = evts.length + d.mEvts;
    if (!evts.length) { $("events-container").replaceChildren(el("div", "empty-state", d.eEvt)); return; }
    var frag = document.createDocumentFragment();
    for (var i = evts.length - 1; i >= 0; i--) {
      var ev = evts[i], row = el("div", "list-row"), head = el("div", "row-head"), tags = el("div", "row-tags");
      head.appendChild(el("span", "row-title mono", "#" + (ev.seq || 0) + " " + (ev.type || "event")));
      head.appendChild(el("span", "panel-meta", ev.toState || ""));
      row.appendChild(head);
      tags.appendChild(el("span", "", ev.taskId || "—"));
      tags.appendChild(el("span", "", ev.repo || "—"));
      tags.appendChild(el("span", "", ev.owner || "—"));
      row.appendChild(tags);
      frag.appendChild(row);
    }
    $("events-container").replaceChildren(frag);
  }

  function authHdr() {
    var h = { "Content-Type": "application/json" }, tok = state.token || $("input-token").value.trim();
    if (tok) h.Authorization = "Bearer " + tok;
    return h;
  }

  function fetchOverview() {
    return window.fetch("/api/v1/flywheel/overview", { cache: "no-store" })
      .then(function (r) { if (!r.ok) throw new Error("HTTP " + r.status); return r.json(); })
      .then(renderOverview)
      .catch(function (e) { showToast(tr().errRef + e.message); });
  }

  function postApprove(taskId, action) {
    state.armedKey = ""; state.armedAct = "";
    window.fetch("/api/v1/flywheel/approve", { method: "POST", headers: authHdr(), body: JSON.stringify({ taskId: taskId, action: action }) })
      .then(function (r) { return r.json().then(function (b) { return { ok: r.ok, st: r.status, b: b }; }); })
      .then(function (res) {
        if (!res.ok) showToast((res.b && res.b.code ? res.b.code + ": " : "") + (res.b && res.b.error ? res.b.error : "HTTP " + res.st));
        else showToast(taskId + " -> " + (res.b.state || action));
        return fetchOverview();
      })
      .catch(function (e) { showToast(tr().errApp + e.message); });
  }

  function onAdmit(evt) {
    evt.preventDefault();
    var fb = $("admit-feedback");
    fb.classList.add("hidden");
    state.token = $("input-token").value.trim();
    var doms = $("input-domains").value.split(",").map(function (s) { return s.trim(); }).filter(Boolean);
    var p = { taskId: $("input-task-id").value.trim(), repo: $("input-repo").value.trim(), owner: $("input-owner").value.trim(), writeDomains: doms };
    window.fetch("/api/v1/flywheel/admit", { method: "POST", headers: authHdr(), body: JSON.stringify(p) })
      .then(function (r) { return r.json().then(function (b) { return { ok: r.ok, st: r.status, b: b }; }); })
      .then(function (res) {
        if (!res.ok) {
          fb.textContent = (res.b && res.b.code ? res.b.code + ": " : "") + (res.b && res.b.error ? res.b.error : "HTTP " + res.st);
          fb.classList.remove("hidden");
          return;
        }
        $("input-task-id").value = ""; $("input-domains").value = "";
        setDrawer(false);
        showToast(tr().okAdmit + (res.b.taskId || p.taskId));
        return fetchOverview();
      })
      .catch(function (e) { fb.textContent = tr().errReq + e.message; fb.classList.remove("hidden"); });
  }

  function connectSSE() {
    if (typeof window.EventSource !== "function") { state.sse = "polling"; syncStatic(); return; }
    var es = new window.EventSource("/api/v1/flywheel/events");
    es.onopen = function () { state.sse = "connected"; syncStatic(); };
    es.addEventListener("overview", function (evt) { try { renderOverview(JSON.parse(evt.data)); } catch (_) {} });
    es.onerror = function () { state.sse = "reconnecting"; syncStatic(); };
  }

  $("lang-toggle").addEventListener("click", function () {
    state.lang = state.lang === "zh" ? "en" : "zh";
    try { window.localStorage.setItem("animus_cockpit_lang", state.lang); } catch (_) {}
    syncStatic();
    if (state.overview) renderOverview(state.overview);
  });
  $("theme-toggle").addEventListener("click", function () {
    var next = curTheme() === "dark" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", next);
    try { window.localStorage.setItem("animus_cockpit_theme", next); } catch (_) {}
    syncStatic();
  });
  $("admit-open").addEventListener("click", function () { setDrawer(true); });
  $("admit-close").addEventListener("click", function () { setDrawer(false); });
  $("admit-cancel").addEventListener("click", function () { setDrawer(false); });
  $("drawer-backdrop").addEventListener("click", function () { setDrawer(false); });
  $("admit-form").addEventListener("submit", onAdmit);
  document.addEventListener("keydown", function (e) { if (e.key === "Escape" && !$("admit-drawer").classList.contains("hidden")) setDrawer(false); });

  try {
    var svT = window.localStorage.getItem("animus_cockpit_theme");
    if (svT === "light" || svT === "dark") document.documentElement.setAttribute("data-theme", svT);
    var svL = window.localStorage.getItem("animus_cockpit_lang");
    if (svL === "zh" || svL === "en") state.lang = svL;
  } catch (_) {}
  syncStatic();
  fetchOverview();
  connectSSE();
})();
