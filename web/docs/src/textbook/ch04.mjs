/**
 * Textbook Chapter 4 (`/textbook/ch04/`):
 * Cognitive End-to-End Sovereign Cryptography (Animus Sovereign Cipher / NSRP v1).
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
import { CH04_SVG } from "./diagrams-p1.mjs";

export function createCh04Page() {
  return {
    outPath: "textbook/ch04/index.html",
    title: "Chapter 4: Animus Sovereign Cipher (NSRP v1) Cryptography — Animus Textbook",
    titleI18nKey: "page.title.tbCh04",
    description:
      "Critique of static keys and proxy-terminated TLS; offline recursive LocusLineageCert attenuation theorem, ephemeral X25519 + hybrid PQ KEM slot, ChaCha20-Poly1305 Double Ratchet with Zeroize, cognitive AAD binding, 5-class adversarial proofs, and relay-blind Cloudflare routing.",
    activeHref: "/textbook/ch04/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch04",
    i18nChunk: "tb-ch04",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch04.kicker",
        kickerEn: "CHAPTER 04 · PART II: SOVEREIGN CRYPTOGRAPHY",
        titleKey: "tb.ch04.title",
        titleEn: "Cognitive End-to-End Sovereign Cryptography (NSRP v1)",
        leadKey: "tb.ch04.lead",
        leadEn:
          "Why TLS termination at a cloud proxy and static bearer keys fail autonomous agents—and how <strong>Animus Sovereign Cipher</strong> (NSRP v1, wire compatibility constant <code>noema-cipher/v1</code>) combines offline attenuated lineage chains, ephemeral X25519 + post-quantum hybridization, Double Ratchet AEAD, and cognitive AAD binding.",
        meta: [
          { key: "tb.ch04.m1", html: "Attenuation Theorem 4.1" },
          { key: "tb.ch04.m2", html: "5-Class Attack Rejection" },
          { key: "tb.ch04.m3", html: "Relay-Blind Zero-Knowledge" },
        ],
      })}

      <h2 id="why-tls-fails" data-docs-i18n="tb.ch04.h2.critique">4.1 Critique of Static API Keys &amp; Proxy-Terminated TLS</h2>
      <p data-docs-i18n="tb.ch04.crit.p1">
        Transport-layer TLS protects bytes only between a host and the nearest cloud reverse proxy or edge worker—where payloads are decrypted into plaintext memory and often logged. Static API keys compound the risk: they offer <strong>no forward secrecy</strong> (compromising a key decrypts archived traffic), <strong>no post-compromise healing</strong>, and <strong>no cryptographic binding</strong> to the agent's cognitive state or Fencing Epoch.
      </p>
      <p data-docs-i18n="tb.ch04.crit.p2">
        <strong>Animus Sovereign Cipher</strong> (implemented strictly in <code>#![forbid(unsafe_code)]</code> Rust under <code>crates/animus-core/src/noema/</code>; wire identifier <code>noema-cipher/v1</code>) treats the edge relay as an untrusted packet forwarder. Every private seed, DH secret, root key, chain key, and single-use message key is wrapped in <code>zeroize::Zeroizing&lt;[u8; 32]&gt;</code> and persisted solely outside git in <code>0700</code>/<code>0600</code> keystores.
      </p>
      ${tbDiagram("tb.ch04.fig1", "Figure 4.1 — Animus Sovereign Cipher (NSRP v1): offline lineage verification, ephemeral X25519 + PQ KEM handshake, Double Ratchet AEAD, and relay-blind Cloudflare forwarding.", CH04_SVG)}

      <h2 id="lineage-certs" data-docs-i18n="tb.ch04.h2.lineage">4.2 Offline Recursive Lineage Certificates &amp; Capability Attenuation</h2>
      <p data-docs-i18n="tb.ch04.lin.p1">
        Spawning parallel Loci across laptops and edge servers must not block on an online Certificate Authority. Any Locus holding <code>can_spawn == true</code> signs an offline <code>LocusLineageCert</code> (wire domain <code>noema-lineage-cert-v1</code>, RFC 8785 JCS) authorizing a child Locus at depth <code>d + 1</code>.
      </p>
      ${tbTheorem(
        "tb.ch04.thm1.lbl",
        "THEOREM 4.1 · MONOTONIC ATTENUATION",
        "tb.ch04.thm1.title",
        "Capability Intersection &amp; Subtree Revocation Soundness",
        `<p data-docs-i18n="tb.ch04.thm1.p1">Let capability mask <code>caps(L) ∈ {0, 1}^5</code> denote the Boolean vector <code>(can_spawn, can_promote_prime, can_read_memory, can_mutate_code, can_hot_upgrade)</code>. Along any valid delegation chain <code>L_0 &rarr; L_1 &rarr; ... &rarr; L_k</code> verified offline against <code>pk_root</code>:</p>
        <p data-docs-i18n="tb.ch04.thm1.p2"><strong>Attenuation Invariant</strong>: Every hop must satisfy <code>caps(L_i) == caps(L_i) ∩ caps(L_{i-1})</code> (i.e. <code>caps(L_i) &sube; caps(L_{i-1})</code>). By induction on depth <code>k</code>, <code>caps(L_k) &sube; caps(L_0)</code>: no compromised child or grandchild can ever amplify its own privilege bits. Furthermore, advancing <code>min_revocation_epoch</code> invalidates every certificate whose <code>revocation_epoch &lt; min_revocation_epoch</code>, pruning an entire compromised branch offline in O(depth) time. ∎</p>`,
      )}

      <h2 id="handshake-ratchet" data-docs-i18n="tb.ch04.h2.ratchet">4.3 Mutual X25519 + Hybrid PQ Handshake &amp; Double Ratchet</h2>
      <p data-docs-i18n="tb.ch04.rat.p1">
        Session establishment uses a two-message authenticated handshake (<code>NoemaHandshakeInit</code> / <code>NoemaHandshakeAck</code>) combining Ed25519 lineage signatures with fresh ephemeral X25519 keys and a reserved post-quantum KEM transcript slot (<code>hybrid_pq_kem_slot = "ml-kem-768-slot-reserved"</code>), ensuring future ML-KEM-768 hybridization slots directly into HKDF-SHA256 without breaking wire schemas.
      </p>
      ${tbFormula(
        "tb.ch04.f1.lbl",
        "EQUATION 4.1 — DIRECTIONAL KEY SCHEDULE & DOUBLE RATCHET STEP",
        `dh_ss         = X25519(eph_sk_local, eph_pk_remote)
transcript    = SHA-256(init_jcs || "\\n" || resp_eph_pk_b64 || "\\n" || hybrid_pq_kem_slot)
(RK, CK_tx, CK_rx) = HKDF-SHA256(ikm = dh_ss, salt = transcript, info = "noema-cipher/v1/session")

Symmetric Step (every message n):
  (msg_key_n, nonce_96, CK_{n+1}) = HKDF-SHA256(CK_n, info = "noema-ratchet-step")
  Zeroize(msg_key_n) immediately after ChaCha20-Poly1305 seal/open

DH Ratchet Step (every 16 frames or on Living Mitosis delta sync):
  (RK', CK') = HKDF-SHA256(X25519(new_sk, peer_pk), salt = RK, info = "noema-dh-ratchet-step")`,
      )}

      <h2 id="cognitive-aad" data-docs-i18n="tb.ch04.h2.aad">4.4 Cognitive Prefix AEAD AAD Binding &amp; 5-Class Attack Proofs</h2>
      <p data-docs-i18n="tb.ch04.aad.p1">
        Encrypting the payload alone is insufficient for multi-agent systems: an attacker who captures a valid ciphertext from Epoch 14 or from a read-only Fork could replay it into Epoch 15 or onto Prime. Animus binds the full cognitive and routing envelope context into ChaCha20-Poly1305 Associated Authenticated Data (<code>noema-envelope-aad-v1</code>):
      </p>
      ${tbFormula(
        "tb.ch04.f2.lbl",
        "EQUATION 4.2 — COGNITIVE AEAD ASSOCIATED DATA FORMULA",
        `AAD := "noema-envelope-aad-v1\\n" || RFC8785_JCS({
  protocol: "noema-cipher/v1", envelopeId, fieldRootId, sessionId,
  senderLocusId, receiverLocusId, fencingEpoch, ratchetStep,
  dhRatchetPkB64, cognitivePrefixHash, taskLineageHash, sentAt
})
aadDigestHex = hex_64(SHA-256(AAD))
(ciphertext, tag_128) = ChaCha20Poly1305_Seal(msg_key_n, nonce_96, plaintext, AAD)`,
      )}
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch04.att.th1">Adversarial Attack Class</th>
              <th data-docs-i18n="tb.ch04.att.th2">Mechanism Blocked By</th>
              <th data-docs-i18n="tb.ch04.att.th3">Self-Test Verification</th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="tb.ch04.att.r1a">1. Envelope Replay</td><td data-docs-i18n="tb.ch04.att.r1b">Monotonic <code>ratchetStep</code> window (bounded skip &le; 64, consumed keys zeroized)</td><td class="tabular"><code>cipher-selftest</code> #1</td></tr>
            <tr><td data-docs-i18n="tb.ch04.att.r2a">2. Stale Fencing Epoch Injection</td><td data-docs-i18n="tb.ch04.att.r2b"><code>fencingEpoch &lt; min_accepted_epoch</code> rejected pre-decrypt + AAD bound</td><td class="tabular"><code>cipher-selftest</code> #2</td></tr>
            <tr><td data-docs-i18n="tb.ch04.att.r3a">3. Cognitive Prefix Drift</td><td data-docs-i18n="tb.ch04.att.r3b">Mismatched 64-hex <code>cognitivePrefixHash</code> breaks Poly1305 MAC &amp; guard</td><td class="tabular"><code>cipher-selftest</code> #3</td></tr>
            <tr><td data-docs-i18n="tb.ch04.att.r4a">4. Cross-Locus Crosstalk</td><td data-docs-i18n="tb.ch04.att.r4b">Altering <code>senderLocusId</code> or <code>receiverLocusId</code> invalidates canonical AAD</td><td class="tabular"><code>cipher-selftest</code> #4</td></tr>
            <tr><td data-docs-i18n="tb.ch04.att.r5a">5. Ciphertext / AAD Bit-Flip</td><td data-docs-i18n="tb.ch04.att.r5b">128-bit Poly1305 authentication tag fails constant-time check fail-closed</td><td class="tabular"><code>cipher-selftest</code> #5</td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="relay-blind" data-docs-i18n="tb.ch04.h2.relay">4.5 Cloudflare Relay-Blind Zero-Knowledge Routing</h2>
      <p data-docs-i18n="tb.ch04.rb.p1">
        In <code>web/app/src/worker/routes/noema.ts</code> and <code>do/session/noema-relay.ts</code>, the Cloudflare Workers edge router enforces strict zero-knowledge boundaries: it inspects only cleartext routing headers (<code>protocol == "noema-cipher/v1"</code>, 64-hex <code>cognitivePrefixHash</code> and <code>aadDigestHex</code>, target host/locus IDs), forwards <code>ciphertextB64</code> untouched to the target <code>HarnessSessionDO</code>, returns <code>relayBlind: true</code>, and redacts <code>ciphertextB64</code> and <code>nonceB64</code> from every structured log line. Even a full edge compromise cannot read past or future agent reasoning.
      </p>

      ${tbExample(
        "tb.ch04.ex1.lbl",
        "WORKED EXAMPLE 4.1",
        "tb.ch04.ex1.title",
        "Offline Verification of a Depth-2 Fork Envelope Across Cloudflare",
        `<p data-docs-i18n="tb.ch04.ex1.p1">Suppose <code>Prime</code> (depth 0, all 5 capabilities = <code>true</code>) delegates <code>Shadow</code> (depth 1, <code>can_hot_upgrade = false</code>), which delegates <code>Fork-7</code> (depth 2, <code>can_promote_prime = false, can_mutate_code = false</code>):</p>
        <ol>
          <li data-docs-i18n="tb.ch04.ex1.li1"><strong>Attenuation Check</strong>: <code>Fork-7 ⊆ Shadow ⊆ Prime</code> holds across all 5 bits; <code>revocationEpoch = 3 &gt;= min(3)</code>.</li>
          <li data-docs-i18n="tb.ch04.ex1.li2"><strong>Seal &amp; Route</strong>: <code>Fork-7</code> seals a 412-byte cognitive delta at <code>ratchetStep = 16</code> (triggering automatic X25519 DH rotation), producing 428 bytes of ChaCha20-Poly1305 ciphertext (412 B + 16 B tag). Cloudflare forwards the envelope with <code>relayBlind: true</code>.</li>
          <li data-docs-i18n="tb.ch04.ex1.li3"><strong>Tamper Probe</strong>: If an intermediary flips 1 bit in <code>fencingEpoch</code> (<code>15 &rarr; 14</code>) or <code>ciphertextB64</code>, <code>Prime</code> recomputes <code>AAD</code>, Poly1305 fails in constant time, and the envelope is dropped without mutating ratchet state.</li>
        </ol>`,
      )}

      ${codeBlock("bash (run local zero-network 5-class adversarial cipher self-test)", `animus noema cipher-selftest
# Verifies offline: lineage attenuation, X25519+PQ HKDF, Double Ratchet DH rotation,
# and fail-closed rejection of all 5 adversarial attack classes.`, "codebar.tbCh04Selftest")}

      ${tbTakeaways([
        { key: "tb.ch04.tk1", html: "Offline Ed25519 <code>LocusLineageCert</code> chains enforce mathematical capability attenuation (<code>child ⊆ parent</code>) and subtree revocation with zero online CA." },
        { key: "tb.ch04.tk2", html: "Ephemeral X25519 + <code>ml-kem-768-slot-reserved</code> + ChaCha20-Poly1305 Double Ratchet with <code>Zeroize</code> provides both forward secrecy and post-compromise healing." },
        { key: "tb.ch04.tk3", html: "Binding <code>cognitivePrefixHash</code>, <code>fencingEpoch</code>, and locus IDs into AEAD AAD mathematically eliminates 5 adversarial attack classes while keeping Cloudflare strictly <code>relayBlind: true</code>." },
      ])}
    `,
  };
}
