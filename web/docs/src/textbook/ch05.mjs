/**
 * Textbook Chapter 5 (`/textbook/ch05/`):
 * Unbounded Parallel Loci & Zero-Downtime Living Mitosis.
 */
import {
  codeBlock,
  tbChapterHeader,
  tbDef,
  tbDiagram,
  tbExample,
  tbFormula,
  tbTakeaways,
  tbTheorem,
} from "../helpers.mjs";
import { CH05_SVG } from "./diagrams-p2.mjs";

export function createCh05Page() {
  return {
    outPath: "textbook/ch05/index.html",
    title: "Chapter 5: Parallel Loci & Zero-Downtime Living Mitosis — Animus Textbook",
    titleI18nKey: "page.title.tbCh05",
    description:
      "Dual-substrate dynamic-port and real OS child-process scheduler, arbitrary-depth Prime lease promotion, 7-stage Living Mitosis handover (27ms switch, 0 dropped requests), fail-closed Shadow rollback proof, and SIGTERM zero-zombie reaping.",
    activeHref: "/textbook/ch05/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch05",
    i18nChunk: "tb-ch05",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch05.kicker",
        kickerEn: "CHAPTER 05 · PART II: LIVING CONTINUITY",
        titleKey: "tb.ch05.title",
        titleEn: "Unbounded Parallel Loci &amp; Zero-Downtime Living Mitosis",
        leadKey: "tb.ch05.lead",
        leadEn:
          "How Animus schedules arbitrary numbers of parallel Loci across both ephemeral loopback TCP ports and real OS child processes—and upgrades its live runtime in <strong>27 ms</strong> with <strong>0 dropped requests</strong> and deterministic fail-closed rollback.",
        meta: [
          { key: "tb.ch05.m1", html: "27 ms Measured Switch" },
          { key: "tb.ch05.m2", html: "0 Dropped Requests" },
          { key: "tb.ch05.m3", html: "0-Zombie SIGTERM Reap" },
        ],
      })}

      <h2 id="dual-substrate" data-docs-i18n="tb.ch05.h2.substrate">5.1 Dual-Substrate Unbounded Parallel Locus Scheduler</h2>
      <p data-docs-i18n="tb.ch05.sub.p1">
        <code>LocusSpawnRequest</code> imposes no artificial small ceiling on parallel execution (<code>count &gt;= 1</code>, up to <code>65,535</code> per directive). Depending on workload isolation requirements, <code>animus-daemon::noema::locus_node</code> materializes spawned Loci on two real substrates:
      </p>
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch05.tbl.sub">Substrate Mode</th>
              <th data-docs-i18n="tb.ch05.tbl.mech">OS &amp; Network Binding</th>
              <th data-docs-i18n="tb.ch05.tbl.use">Ideal Use Case &amp; Lifecycle</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td><strong data-docs-i18n="tb.ch05.s1.name">Lightweight Real-Port</strong></td>
              <td><code>127.0.0.1:0</code> (OS ephemeral TCP port)</td>
              <td data-docs-i18n="tb.ch05.s1.desc">Millisecond spawn of 10+ concurrent Loci, each with independent <code>NoemaKeypair</code>, <code>/health</code>, <code>/noema/handshake</code>, and <code>/noema/envelopes</code> listeners.</td>
            </tr>
            <tr>
              <td><strong data-docs-i18n="tb.ch05.s2.name">Dedicated OS Subprocess</strong><br/>(<code>--os-process</code>)</td>
              <td><code>std::env::current_exe()</code><br/>+ isolated <code>&lt;profile&gt;/noema/loci/&lt;id&gt;/</code></td>
              <td data-docs-i18n="tb.ch05.s2.desc">Hard kernel memory/crash isolation with real OS <code>pid</code>, compatible with both Route A Multicall <code>animus daemon</code> and standalone <code>animus-daemon</code>.</td>
            </tr>
          </tbody>
        </table>
      </div>

      <h2 id="arbitrary-promotion" data-docs-i18n="tb.ch05.h2.promote">5.2 Arbitrary-Depth Child Promotion to Prime</h2>
      <p data-docs-i18n="tb.ch05.pro.p1">
        Because every Locus carries an offline verifiable <code>LocusLineageCert</code> back to <code>pk_root</code>, leadership promotion is not restricted to depth-1 children. Any active Locus at depth <code>D</code> holding <code>can_promote_prime == true</code> can be promoted via <code>POST /api/v1/noema/loci/{locusId}/promote</code>: the supervisor verifies lineage continuity and <code>revocationEpoch</code>, transitions the outgoing Prime to <code>Draining</code>, signs a new <code>SovereigntyLease(E + 1)</code>, and redirects live routing atomically.
      </p>

      <h2 id="seven-stage-mitosis" data-docs-i18n="tb.ch05.h2.mitosis">5.3 Seven-Stage Zero-Downtime Living Mitosis State Machine</h2>
      <p data-docs-i18n="tb.ch05.mit.p1">
        Conventional daemon upgrades execute <code>systemctl restart</code>, violently severing active SSE streams and half-finished ACP turns. <strong>Living Mitosis</strong> borrows cell division: before touching the running binary, Primary spawns a verified twin Shadow, transfers an encrypted cognitive checkpoint, hands off live sovereignty at <code>Epoch E+1</code>, upgrades itself under Shadow's protective umbrella, syncs encrypted deltas back via fresh X25519 DH rotation, and reclaims sovereignty at <code>Epoch E+2</code>.
      </p>
      ${tbDiagram("tb.ch05.fig1", "Figure 5.1 — Seven-stage Living Mitosis state machine (27 ms handover) with fail-closed Shadow retention on candidate probe failure.", CH05_SVG)}
      ${tbDef(
        "tb.ch05.def1.lbl",
        "DEFINITION 5.1",
        "tb.ch05.def1.title",
        "Cross-Language Zero-Downtime Mitosis Invariant",
        `<p data-docs-i18n="tb.ch05.def1.p1">Locked across Rust, Go, Kotlin, and TypeScript in Golden Contract <code>v03-noema-field-cipher.json</code>, a <code>MitosisUpgradeRun</code> satisfies zero downtime if and only if both <code>dropped_requests == 0</code> and its terminal stage is either <code>PrimaryReclaimed</code> (upgrade succeeded at <code>E+2</code>) or <code>RolledBackToShadow</code> (candidate rejected, Shadow retained permanently at <code>E+1</code>).</p>`,
      )}
      ${tbFormula(
        "tb.ch05.f1.lbl",
        "EQUATION 5.1 — ZERO-DOWNTIME & CONTINUOUS SOVEREIGNTY CONTRACT",
        `is_zero_downtime(run) <==>
  (run.dropped_requests == 0)
  AND (run.stage in { PrimaryReclaimed,
                      RolledBackToShadow })

Success Path:
  Epoch E (Primary) -> Epoch E+1 (Shadow ActingPrime)
                    -> Epoch E+2 (PrimaryReclaimed)

Rollback Path:
  Epoch E (Primary) -> Epoch E+1 (Shadow ActingPrime)
                    -> Epoch E+1 (RolledBackToShadow)`,
      )}

      <h2 id="fail-closed-rollback" data-docs-i18n="tb.ch05.h2.rollback">5.4 Fail-Closed Rollback Proof &amp; Zero-Zombie Reaping</h2>
      ${tbTheorem(
        "tb.ch05.thm1.lbl",
        "THEOREM 5.1 · FAIL-CLOSED SAFETY",
        "tb.ch05.thm1.title",
        "Uninterrupted Sovereignty Under Candidate Upgrade Failure",
        `<p data-docs-i18n="tb.ch05.thm1.p1"><strong>Claim</strong>: If the candidate binary crashes, fails its <code>/healthz</code> readiness probe, or exhibits cognitive prefix mismatch during Stage 6 (<code>PrimaryUpgrading</code>), live request processing experiences zero dropped requests and zero sovereignty gap.</p>
        <p data-docs-i18n="tb.ch05.thm1.p2"><strong>Proof</strong>: Sovereignty moved to Shadow via <code>SovereigntyLease(E+1)</code> in Stage 5 <em>before</em> Primary began mutating its binary in Stage 6. Because Primary can reclaim sovereignty only by presenting verified readiness probes and acquiring <code>Lease(E+2)</code> in Stage 7, any Stage 6 failure simply aborts the transition to <code>E+2</code>. Shadow never yields <code>Lease(E+1)</code>, transitions the run record to <code>RolledBackToShadow</code> (<code>rolledBack = true</code>), and continues serving 100% of live traffic seamlessly. ∎</p>`,
      )}
      <p data-docs-i18n="tb.ch05.reap.p1">
        When an OS-subprocess Locus retires or a daemon shuts down, the supervisor executes deterministic <strong>zero-zombie process reaping</strong>: it sends <code>SIGTERM</code> to the exact child PID, awaits clean drain up to a bounded grace timeout, escalates to <code>SIGKILL</code> only if unresponsive, and unconditionally calls <code>wait()</code> so no defunct zombie entries accumulate in the kernel process table.
      </p>

      ${tbExample(
        "tb.ch05.ex1.lbl",
        "WORKED EXAMPLE 5.1",
        "tb.ch05.ex1.title",
        "Measured 27 ms Living Mitosis Timing Trace",
        `<p data-docs-i18n="tb.ch05.ex1.p1">Live loopback benchmark on Linux <code>x86_64</code> across <code>animus noema mitosis</code> under concurrent HTTP load (<code>Epoch 8 &rarr; 9 &rarr; 10</code>):</p>
        <ol>
          <li data-docs-i18n="tb.ch05.ex1.li1"><strong>0–6 ms (Stages 1–2)</strong>: Lock Prime at Epoch 8, compute live <code>cognitivePrefixHash</code>, bind Shadow on ephemeral port <code>127.0.0.1:41892</code>.</li>
          <li data-docs-i18n="tb.ch05.ex1.li2"><strong>6–14 ms (Stages 3–4)</strong>: Complete ephemeral X25519+Ed25519 NSRP handshake, seal <code>checkpointEnvelopeId</code> (NSRP #1), verify Shadow <code>/health</code> parity.</li>
          <li data-docs-i18n="tb.ch05.ex1.li3"><strong>14–21 ms (Stages 5–6)</strong>: Mint <code>Lease(Epoch 9)</code> to Shadow (<code>ActingPrime</code>), hot-reload Primary core, validate candidate probe.</li>
          <li data-docs-i18n="tb.ch05.ex1.li4"><strong>21–27 ms (Stage 7)</strong>: Shadow triggers fresh X25519 DH rotation, seals <code>deltaEnvelopeId</code> (NSRP #2), Primary merges delta &amp; reclaims <code>Epoch 10</code>. Total elapsed: <strong>27 ms</strong>, <strong>0 dropped requests</strong>.</li>
        </ol>`,
      )}

      ${codeBlock("bash (run live Mitosis upgrade & fail-closed rollback drill)", `# Execute real zero-downtime Living Mitosis upgrade:
animus noema mitosis

# Exercise fail-closed rollback (Stage 6 probe failure):
animus noema mitosis --simulate-failure
# Expected: stage=rolled_back_to_shadow
#           rolled_back=true dropped_requests=0`, "codebar.tbCh05Mitosis")}

      ${tbTakeaways([
        { key: "tb.ch05.tk1", html: "Dual-substrate scheduling pairs millisecond ephemeral-port Loci with hard-isolated OS child processes (<code>--os-process</code>) and zero-zombie reaping." },
        { key: "tb.ch05.tk2", html: "Living Mitosis achieves measured <code>27 ms</code> live handovers by transferring sovereignty to an encrypted twin <em>before</em> upgrading Primary." },
        { key: "tb.ch05.tk3", html: "Both success (<code>PrimaryReclaimed</code>) and failure (<code>RolledBackToShadow</code>) mathematically preserve <code>dropped_requests == 0</code>." },
      ])}
    `,
  };
}
