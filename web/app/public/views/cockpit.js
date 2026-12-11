export const ANIMUS_COCKPIT_MANIFEST = Object.freeze({
  extensionId: "animus.cockpit.v1",
  schemaVersion: 1,
  zeroFork: true,
  slots: Object.freeze([
    "flywheel",
    "write_domain_locks",
    "prefix_cache_gauge",
    "guardrail_receipts",
    "evolution_draft_queue",
  ]),
  endpoints: Object.freeze({
    projection: "/api/v1/cockpit",
    friction: "/api/v1/cockpit/friction",
    sweep: "/api/v1/cockpit/sweep",
  }),
});

const el = (doc, tag, cls, txt) => {
  const n = doc.createElement(tag);
  if (cls) n.className = cls;
  if (txt !== undefined && txt !== null) n.textContent = String(txt);
  return n;
};

const pct = (v) => {
  const n = Number(v);
  return Number.isFinite(n) ? `${(Math.max(0, Math.min(1, n)) * 100).toFixed(1)}%` : "0.0%";
};

const killDay = (ms) => {
  const n = Number(ms);
  return Number.isFinite(n) && n > 0 ? new Date(n).toISOString().slice(0, 10) : "—";
};

const tone = (s) => (s === "breach" ? "cockpit-gauge-breach" : s === "warning" ? "cockpit-gauge-warn" : "cockpit-gauge-ok");

const kv = (doc, p, k, v, cls = "") => {
  const r = el(doc, "div", "kv-row");
  r.appendChild(el(doc, "span", "kv-key", k));
  r.appendChild(el(doc, "span", cls ? `kv-val tabular ${cls}` : "kv-val tabular", v));
  p.appendChild(r);
};

const slot = (doc, root, id, title, tail) => {
  const sec = el(doc, "section", "wb-section cockpit-slot");
  sec.setAttribute("data-slot", id);
  const head = el(doc, "div", "wb-section-head");
  head.appendChild(el(doc, "h3", "wb-section-title", title));
  if (tail) head.appendChild(tail);
  sec.appendChild(head);
  root.appendChild(sec);
  return sec;
};

export function mountAnimusCockpit(container, options = {}) {
  const doc = options.documentRef || (typeof document !== "undefined" ? document : null);
  if (!container || !doc) throw new Error("mountAnimusCockpit requires container and document");

  const root = el(doc, "div", "cockpit-root");
  root.setAttribute("data-extension-id", ANIMUS_COCKPIT_MANIFEST.extensionId);
  container.textContent = "";
  container.appendChild(root);

  let destroyed = false;

  function render(projection) {
    if (destroyed) return;
    root.textContent = "";
    const d = projection && typeof projection === "object" ? projection : {};
    const fw = d.flywheel || {};
    const lk = d.writeDomainLocks || {};
    const gg = d.prefixCacheGauge || {};
    const rc = Array.isArray(d.guardrailReceipts) ? d.guardrailReceipts : [];
    const eq = d.evolutionDraftQueue || {};
    const dr = Array.isArray(eq.drafts) ? eq.drafts : [];

    const health = String(fw.health || "healthy");
    const fwSec = slot(doc, root, "flywheel", "Flywheel", el(doc, "span", `cockpit-pill cockpit-pill-${health}`, health));
    const fwKv = el(doc, "div", "kv-list");
    kv(doc, fwKv, "Evaluations", Number(fw.totalEvaluations || 0));
    kv(doc, fwKv, "Allow / Deny", `${Number(fw.allowedCount || 0)} / ${Number(fw.deniedCount || 0)}`);
    kv(doc, fwKv, "Friction Events", Number(fw.frictionEvents || 0));
    kv(doc, fwKv, "Auto-Promoted Drafts", Number(fw.autoPromotedDrafts || 0));
    fwSec.appendChild(fwKv);

    const ratio = Number.isFinite(Number(gg.aggregateRatio)) ? Number(gg.aggregateRatio) : 1;
    const thr = Number.isFinite(Number(gg.threshold)) ? Number(gg.threshold) : 0.95;
    const gs = String(gg.state || "healthy");
    const gSec = slot(doc, root, "prefix_cache_gauge", "Prefix Cache Gauge", el(doc, "span", `cockpit-pill ${tone(gs)} tabular`, `${pct(ratio)} / ${pct(thr)}`));
    const prog = el(doc, "progress", `cockpit-progress ${tone(gs)}`);
    prog.setAttribute("max", "100");
    prog.setAttribute("value", String(Math.round(Math.max(0, Math.min(1, ratio)) * 100)));
    gSec.appendChild(prog);
    const gKv = el(doc, "div", "kv-list");
    kv(doc, gKv, "Stable / Total Turns", `${Number(gg.stableTurns || 0)} / ${Number(gg.totalTurns || 0)}`);
    kv(doc, gKv, "Breached Sessions", Number(gg.breachedSessions || 0));
    gSec.appendChild(gKv);

    const lSec = slot(doc, root, "write_domain_locks", "UDS Write-Domain Locks", el(doc, "span", "kv-val tabular", `${Number(lk.activeCount || 0)} active · ${Number(lk.conflictCount || 0)} conflicts`));
    const locks = Array.isArray(lk.activeLocks) ? lk.activeLocks : [];
    if (locks.length === 0) {
      lSec.appendChild(el(doc, "div", "muted", "No active write-domain leases."));
    } else {
      const list = el(doc, "div", "kv-list");
      for (const l of locks) {
        const ps = Array.isArray(l.paths) ? l.paths.join(", ") : "";
        kv(doc, list, String(l.owner || "worker"), `${ps} (#${l.fence_token ?? l.fenceToken ?? 0})`, "mono");
      }
      lSec.appendChild(list);
    }

    const rSec = slot(doc, root, "guardrail_receipts", "Guardrail Receipts", el(doc, "span", "kv-val tabular", String(rc.length)));
    if (rc.length === 0) {
      rSec.appendChild(el(doc, "div", "muted", "No guardrail receipts recorded."));
    } else {
      const list = el(doc, "div", "kv-list");
      for (const it of rc.slice(-8).reverse()) {
        kv(doc, list, String(it.op || "evaluate"), it.code ? `${it.decision}:${it.code}` : String(it.decision || "allow"), "mono");
      }
      rSec.appendChild(list);
    }

    let sweepBtn = null;
    if (typeof options.onSweep === "function") {
      sweepBtn = el(doc, "button", "btn btn-ghost btn-sm", "Sweep Kill Dates");
      sweepBtn.type = "button";
      sweepBtn.addEventListener("click", () => options.onSweep());
    }
    const eSec = slot(doc, root, "evolution_draft_queue", "Evolution Draft Queue", sweepBtn);
    const eKv = el(doc, "div", "kv-list");
    kv(doc, eKv, "Queued / Promoted / Pruned", `${Number(eq.queuedCount || 0)} / ${Number(eq.promotedCount || 0)} / ${Number(eq.prunedCount || 0)}`);
    eSec.appendChild(eKv);
    if (dr.length === 0) {
      eSec.appendChild(el(doc, "div", "muted", "No friction-promoted drafts queued."));
    } else {
      const list = el(doc, "div", "kv-list");
      for (const x of dr.slice(0, 8)) {
        kv(doc, list, `${x.draftId || "draft"} (${x.occurrenceCount || 0}x)`, `${x.status || "queued"} · kill ${killDay(x.killDateMs)}`, "mono");
      }
      eSec.appendChild(list);
    }
  }

  if (options.initialProjection) render(options.initialProjection);

  return {
    manifest: ANIMUS_COCKPIT_MANIFEST,
    update: render,
    destroy() {
      destroyed = true;
      root.textContent = "";
    },
  };
}
