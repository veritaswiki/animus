/**
 * Cryptographic primitives for Animus A2A Relay Hub:
 * - RFC 8785 JSON Canonicalization Scheme (JCS)
 * - Dual-path `workerd` Ed25519 verification (`Ed25519` + `NODE-ED25519`)
 * - RFC 7515 AgentCard detached JWS verification (`alg: "EdDSA"`)
 * - Harness-to-Harness Ed25519 short-lived Bearer JWT verification (`b256`, `jti`, `aud`, `exp`)
 * - Hub PKCS#8 Guarded Approval Attestation signing & verification (`EdDSA` / Ed25519 ONLY, fail-closed)
 */

import type {
  AgentCard,
  ApprovalAttestation,
  ApprovalAttestationPayload,
  Channel,
} from "../../../../../web/app/src/shared/a2a.ts";
import { isUnsafeDevNoAuthEnabled } from "./env.ts";

export const APPROVAL_ATTESTATION_DOMAIN = "animus-approval-attestation-v1\n";

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export function toArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
}

export function utf8ToBytes(value: string): Uint8Array {
  return textEncoder.encode(value);
}

export function bytesToUtf8(bytes: Uint8Array): string {
  return textDecoder.decode(bytes);
}

export function base64Encode(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.byteLength; i++) {
    binary += String.fromCharCode(bytes[i]!);
  }
  return btoa(binary);
}

export function base64Decode(input: string): Uint8Array {
  const normalized = input.replace(/\s+/g, "");
  const binary = atob(normalized);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

export function base64UrlEncode(bytes: Uint8Array): string {
  return base64Encode(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function base64UrlDecode(input: string): Uint8Array {
  const padded = input.replace(/-/g, "+").replace(/_/g, "/");
  const padLen = (4 - (padded.length % 4)) % 4;
  return base64Decode(padded + "=".repeat(padLen));
}

export function randomBase64Url(numBytes = 32): string {
  const bytes = new Uint8Array(numBytes);
  crypto.getRandomValues(bytes);
  return base64UrlEncode(bytes);
}

export async function sha256Bytes(data: Uint8Array | string): Promise<Uint8Array> {
  const bytes = typeof data === "string" ? utf8ToBytes(data) : data;
  const digest = await crypto.subtle.digest("SHA-256", toArrayBuffer(bytes));
  return new Uint8Array(digest);
}

export async function sha256Hex(data: Uint8Array | string): Promise<string> {
  const digest = await sha256Bytes(data);
  let hex = "";
  for (let i = 0; i < digest.byteLength; i++) {
    hex += digest[i]!.toString(16).padStart(2, "0");
  }
  return hex;
}

export async function sha256Base64Url(data: Uint8Array | string): Promise<string> {
  return base64UrlEncode(await sha256Bytes(data));
}

export function timingSafeEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) return false;
  let diff = 0;
  for (let i = 0; i < a.byteLength; i++) {
    diff |= a[i]! ^ b[i]!;
  }
  return diff === 0;
}

/**
 * RFC 8785 JSON Canonicalization Scheme (JCS):
 * - Object keys sorted by UTF-16 code unit order (JS `<` / `>`)
 * - Undefined object properties omitted
 * - No insignificant whitespace
 */
export function canonicalizeJson(value: unknown): string {
  if (value === null || typeof value === "boolean" || typeof value === "string") {
    return JSON.stringify(value);
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new Error("RFC 8785 JCS does not allow non-finite numbers");
    }
    return Object.is(value, -0) ? "0" : JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    const parts = value.map((item) => (item === undefined ? "null" : canonicalizeJson(item)));
    return `[${parts.join(",")}]`;
  }
  if (typeof value === "object") {
    const obj = value as Record<string, unknown>;
    const keys = Object.keys(obj)
      .filter((k) => obj[k] !== undefined)
      .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    const entries = keys.map((k) => `${JSON.stringify(k)}:${canonicalizeJson(obj[k])}`);
    return `{${entries.join(",")}}`;
  }
  throw new Error(`Unsupported JCS value type: ${typeof value}`);
}

/**
 * Domain-separated transcript signed by `animus-daemon` during outbound WS auth handshake.
 */
export function buildRelayAuthTranscript(
  hubOrigin: string,
  harnessId: string,
  channel: Channel,
  nonce: string,
  ts: number,
): string {
  return `animus-relay-auth-v1\n${hubOrigin}\n${harnessId}\n${channel}\n${nonce}\n${ts}`;
}

/**
 * Domain-separated Proof-of-Possession transcript signed by `animus-daemon` during enrollment.
 */
export function buildEnrollPopTranscript(
  token: string,
  harnessId: string,
  channel: Channel,
  keyId: string,
): string {
  return `animus-enroll-v1\n${token}\n${harnessId}\n${channel}\n${keyId}`;
}

/**
 * Domain-separated RFC 8785 JCS transcript signed by the Relay Hub for Guarded Approval Attestations.
 * Byte-for-byte aligned with `crates/animus-protocol/src/security.rs` and `contracts/golden/approval-attestation-vector.json`.
 */
export function buildApprovalAttestationTranscript(payload: ApprovalAttestationPayload): string {
  return `${APPROVAL_ATTESTATION_DOMAIN}${canonicalizeJson(payload)}`;
}

/**
 * Verifies a Guarded Approval Attestation against a raw 32-byte Ed25519 public key.
 * Enforces `alg === "EdDSA"` (strictly matching Rust `animus-daemon` verification).
 */
export async function verifyApprovalAttestationWithPublicKey(
  attestation: ApprovalAttestation,
  pubKeyRaw: Uint8Array,
  expectedKeyId?: string,
): Promise<boolean> {
  if (attestation.alg !== "EdDSA") {
    return false;
  }
  if (expectedKeyId && attestation.keyId !== expectedKeyId) {
    return false;
  }
  let sigBytes: Uint8Array;
  try {
    sigBytes = base64UrlDecode(attestation.signature);
  } catch {
    return false;
  }
  const transcript = utf8ToBytes(buildApprovalAttestationTranscript(attestation.payload));
  return verifyEd25519(pubKeyRaw, sigBytes, transcript);
}

/**
 * Cloudflare Workers (`workerd`) compatible Ed25519 signature verifier.
 * Tries standard WebCrypto `Ed25519` first, then legacy `NODE-ED25519`.
 */
export async function verifyEd25519(
  pubKeyRaw: Uint8Array,
  signature: Uint8Array,
  message: Uint8Array,
): Promise<boolean> {
  if (pubKeyRaw.byteLength !== 32 || signature.byteLength !== 64) {
    return false;
  }
  const algos: Array<SubtleCryptoImportKeyAlgorithm> = [
    { name: "Ed25519" },
    { name: "NODE-ED25519", namedCurve: "NODE-ED25519" },
  ];
  for (const algo of algos) {
    try {
      const key = await crypto.subtle.importKey("raw", toArrayBuffer(pubKeyRaw), algo, false, [
        "verify",
      ]);
      const verifyAlgo = typeof algo === "string" ? algo : { name: algo.name };
      return await crypto.subtle.verify(
        verifyAlgo,
        key,
        toArrayBuffer(signature),
        toArrayBuffer(message),
      );
    } catch {
      // Try next compatible runtime algorithm identifier.
    }
  }
  return false;
}

/**
 * Verifies an RFC 7515 detached JWS signature on an A2A v1.0.1 AgentCard using RFC 8785 JCS.
 */
export async function verifyAgentCardJws(
  card: AgentCard,
  pubKeyRaw: Uint8Array,
  expectedKeyId?: string,
): Promise<{ ok: true; keyId: string } | { ok: false; reason: string }> {
  const sigs = card.signatures;
  if (!Array.isArray(sigs) || sigs.length === 0) {
    return { ok: false, reason: "AgentCard is missing required RFC 7515 JWS signatures[]" };
  }

  const cardWithoutSigs: Record<string, unknown> = { ...card };
  delete cardWithoutSigs.signatures;
  const jcsPayload = canonicalizeJson(cardWithoutSigs);
  const payloadB64Url = base64UrlEncode(utf8ToBytes(jcsPayload));

  for (const entry of sigs) {
    if (!entry || typeof entry.protected !== "string" || typeof entry.signature !== "string") {
      continue;
    }
    let header: Record<string, unknown>;
    try {
      header = JSON.parse(bytesToUtf8(base64UrlDecode(entry.protected))) as Record<string, unknown>;
    } catch {
      continue;
    }
    if (header.alg !== "EdDSA") continue;
    const kid = typeof header.kid === "string" ? header.kid : "";
    if (expectedKeyId && kid && kid !== expectedKeyId) continue;

    let sigBytes: Uint8Array;
    try {
      sigBytes = base64UrlDecode(entry.signature);
    } catch {
      continue;
    }

    const signingInput = utf8ToBytes(`${entry.protected}.${payloadB64Url}`);
    const valid = await verifyEd25519(pubKeyRaw, sigBytes, signingInput);
    if (valid) {
      return { ok: true, keyId: kid || expectedKeyId || "unknown" };
    }
  }

  return { ok: false, reason: "AgentCard JWS signature verification failed" };
}

export interface VerifiedHarnessJwt {
  callerHarnessId: string;
  keyId: string;
  jti: string;
  iat: number;
  exp: number;
}

/**
 * Verifies a short-lived Ed25519 Bearer JWT issued by Harness A calling Harness B over A2A v1.0.
 * Enforces: alg=EdDSA, iss="harness:<callerId>", aud===expectedAudience, 120s max TTL,
 * non-empty `jti`, and `b256 === base64url(SHA-256(rawBodyBytes))`.
 */
export async function verifyHarnessPeerJwt(
  token: string,
  expectedAudience: string,
  rawBodyBytes: Uint8Array,
  lookupHarnessKey: (
    harnessId: string,
  ) => Promise<{ ed25519PubkeyB64: string; keyId: string; revoked: boolean } | null>,
  nowSec = Math.floor(Date.now() / 1000),
): Promise<{ ok: true; claims: VerifiedHarnessJwt } | { ok: false; reason: string }> {
  const parts = token.split(".");
  if (parts.length !== 3) {
    return { ok: false, reason: "Malformed JWT structure" };
  }
  const [headerB64, payloadB64, sigB64] = parts as [string, string, string];

  let header: Record<string, unknown>;
  let payload: Record<string, unknown>;
  try {
    header = JSON.parse(bytesToUtf8(base64UrlDecode(headerB64))) as Record<string, unknown>;
    payload = JSON.parse(bytesToUtf8(base64UrlDecode(payloadB64))) as Record<string, unknown>;
  } catch {
    return { ok: false, reason: "Failed to decode JWT header or payload" };
  }

  if (header.alg !== "EdDSA") {
    return { ok: false, reason: `Unsupported harness JWT alg '${String(header.alg)}'` };
  }
  const iss = typeof payload.iss === "string" ? payload.iss : "";
  if (!iss.startsWith("harness:") || iss.length <= "harness:".length) {
    return { ok: false, reason: "Invalid harness JWT issuer" };
  }
  const callerHarnessId = iss.slice("harness:".length);

  if (payload.aud !== expectedAudience) {
    return { ok: false, reason: "Harness JWT audience mismatch" };
  }
  const iat = typeof payload.iat === "number" ? payload.iat : NaN;
  const exp = typeof payload.exp === "number" ? payload.exp : NaN;
  if (!Number.isFinite(iat) || !Number.isFinite(exp)) {
    return { ok: false, reason: "Harness JWT missing numeric iat/exp" };
  }
  if (exp - iat > 120 || exp <= nowSec || iat > nowSec + 30) {
    return { ok: false, reason: "Harness JWT expired or exceeds 120s max lifetime" };
  }
  const jti = typeof payload.jti === "string" ? payload.jti.trim() : "";
  if (jti.length < 8) {
    return { ok: false, reason: "Harness JWT missing unique jti claim" };
  }

  const expectedB256 = await sha256Base64Url(rawBodyBytes);
  if (typeof payload.b256 !== "string" || payload.b256 !== expectedB256) {
    return { ok: false, reason: "Harness JWT body digest (b256) mismatch" };
  }

  const keyRecord = await lookupHarnessKey(callerHarnessId);
  if (!keyRecord) {
    return { ok: false, reason: `Unknown caller harness '${callerHarnessId}'` };
  }
  if (keyRecord.revoked) {
    return { ok: false, reason: `Caller harness '${callerHarnessId}' is revoked` };
  }
  const headerKid = typeof header.kid === "string" ? header.kid : "";
  if (headerKid && headerKid !== keyRecord.keyId) {
    return { ok: false, reason: "Harness JWT kid mismatch" };
  }

  let pubKeyRaw: Uint8Array;
  let sigBytes: Uint8Array;
  try {
    pubKeyRaw = base64UrlDecode(keyRecord.ed25519PubkeyB64);
    sigBytes = base64UrlDecode(sigB64);
  } catch {
    return { ok: false, reason: "Malformed harness key or signature encoding" };
  }

  const signingInput = utf8ToBytes(`${headerB64}.${payloadB64}`);
  const verified = await verifyEd25519(pubKeyRaw, sigBytes, signingInput);
  if (!verified) {
    return { ok: false, reason: "Invalid Ed25519 signature on harness JWT" };
  }

  return {
    ok: true,
    claims: {
      callerHarnessId,
      keyId: keyRecord.keyId,
      jti,
      iat,
      exp,
    },
  };
}

export interface HubPublicKeyInfo {
  hubKeyId: string;
  hubPubKeyB64: string;
  alg: "EdDSA";
  jwk: JsonWebKey & { kid?: string };
}

export class HubSigner {
  private readonly privateKey: CryptoKey;
  private readonly publicKey: CryptoKey;
  private readonly info: HubPublicKeyInfo;

  private constructor(privateKey: CryptoKey, publicKey: CryptoKey, info: HubPublicKeyInfo) {
    this.privateKey = privateKey;
    this.publicKey = publicKey;
    this.info = info;
  }

  /**
   * Loads the Hub signing key from base64 PKCS#8 DER (Ed25519 ONLY — `alg: "EdDSA"`).
   * Rejects ECDSA/P-256 or raw private keys to maintain strict byte-level parity with Rust `animus-daemon`.
   */
  static async fromPkcs8Base64(pkcs8Base64: string, keyId?: string): Promise<HubSigner> {
    const clean = pkcs8Base64
      .replace(/-----BEGIN [A-Z ]+-----/g, "")
      .replace(/-----END [A-Z ]+-----/g, "")
      .replace(/\s+/g, "");
    const pkcs8Bytes = base64Decode(clean);

    let priv: CryptoKey;
    try {
      priv = await crypto.subtle.importKey(
        "pkcs8",
        toArrayBuffer(pkcs8Bytes),
        { name: "Ed25519" },
        true,
        ["sign"],
      );
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      throw new Error(
        `ANIMUS_HUB_SIGNING_KEY_PKCS8 must be a valid Ed25519 PKCS#8 private key (only EdDSA is supported to match animus-daemon): ${detail}`,
      );
    }

    const jwk = (await crypto.subtle.exportKey("jwk", priv)) as JsonWebKey;
    const pubJwk: JsonWebKey = {
      kty: jwk.kty,
      crv: jwk.crv,
      x: jwk.x,
      ext: true,
    };
    const pub = await crypto.subtle.importKey("jwk", pubJwk, { name: "Ed25519" }, true, ["verify"]);
    const rawPub = new Uint8Array((await crypto.subtle.exportKey("raw", pub)) as ArrayBuffer);
    const computedKid = keyId || `hub-ed25519-${(await sha256Hex(rawPub)).slice(0, 12)}`;
    return new HubSigner(priv, pub, {
      hubKeyId: computedKid,
      hubPubKeyB64: base64UrlEncode(rawPub),
      alg: "EdDSA",
      jwk: { ...pubJwk, kid: computedKid, alg: "EdDSA", use: "sig" },
    });
  }

  /**
   * Generates an ephemeral Ed25519 keypair exclusively for explicit local dev mode (`ANIMUS_DEV_UNSAFE_NO_AUTH=true`)
   * and automated tests.
   */
  static async generateEphemeral(keyId = "hub-dev-ephemeral"): Promise<HubSigner> {
    const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, [
      "sign",
      "verify",
    ])) as CryptoKeyPair;
    const rawPub = new Uint8Array(
      (await crypto.subtle.exportKey("raw", kp.publicKey)) as ArrayBuffer,
    );
    const pubJwk = (await crypto.subtle.exportKey("jwk", kp.publicKey)) as JsonWebKey;
    return new HubSigner(kp.privateKey, kp.publicKey, {
      hubKeyId: keyId,
      hubPubKeyB64: base64UrlEncode(rawPub),
      alg: "EdDSA",
      jwk: { ...pubJwk, kid: keyId, alg: "EdDSA", use: "sig" },
    });
  }

  getPublicKeyInfo(): HubPublicKeyInfo {
    return this.info;
  }

  /**
   * Signs a Guarded Approval Attestation canonically bound to `diffSha256` & `nonce` using Ed25519 (`EdDSA`).
   */
  async signApprovalAttestation(
    payload: ApprovalAttestationPayload,
  ): Promise<ApprovalAttestation> {
    const transcript = utf8ToBytes(buildApprovalAttestationTranscript(payload));
    const sigBuf = await crypto.subtle.sign(
      { name: "Ed25519" },
      this.privateKey,
      toArrayBuffer(transcript),
    );
    return {
      payload,
      keyId: this.info.hubKeyId,
      alg: "EdDSA",
      signature: base64UrlEncode(new Uint8Array(sigBuf)),
    };
  }

  async verifyApprovalAttestation(attestation: ApprovalAttestation): Promise<boolean> {
    if (attestation.keyId !== this.info.hubKeyId || attestation.alg !== "EdDSA") {
      return false;
    }
    const transcript = utf8ToBytes(buildApprovalAttestationTranscript(attestation.payload));
    let sigBytes: Uint8Array;
    try {
      sigBytes = base64UrlDecode(attestation.signature);
    } catch {
      return false;
    }
    return crypto.subtle.verify(
      { name: "Ed25519" },
      this.publicKey,
      toArrayBuffer(sigBytes),
      toArrayBuffer(transcript),
    );
  }
}

let cachedProdSignerFingerprint: string | null = null;
let cachedProdSigner: HubSigner | null = null;
let cachedDevSigner: HubSigner | null = null;

export function clearHubSignerCache(): void {
  cachedProdSignerFingerprint = null;
  cachedProdSigner = null;
  cachedDevSigner = null;
}

/**
 * Resolves the active Ed25519 Hub signing key (strictly Fail-Closed):
 * - When `ANIMUS_HUB_SIGNING_KEY_PKCS8` is configured, loads & caches by SHA-256 digest fingerprint.
 * - When unconfigured, returns `null` (refuses signing) UNLESS `isUnsafeDevNoAuthEnabled(env)` is true
 *   (i.e. non-production `ENVIRONMENT` AND explicit `ANIMUS_DEV_UNSAFE_NO_AUTH === "true"`).
 */
export async function resolveHubSigner(env: {
  ENVIRONMENT?: string;
  ANIMUS_HUB_SIGNING_KEY_PKCS8?: string;
  ANIMUS_HUB_SIGNING_KEY_ID?: string;
  ANIMUS_DEV_UNSAFE_NO_AUTH?: string;
}): Promise<HubSigner | null> {
  const rawPkcs8 = env.ANIMUS_HUB_SIGNING_KEY_PKCS8?.trim();
  if (rawPkcs8 && rawPkcs8.length > 0) {
    const keyFingerprint = await sha256Hex(`${env.ANIMUS_HUB_SIGNING_KEY_ID ?? ""}:${rawPkcs8}`);
    if (cachedProdSigner && cachedProdSignerFingerprint === keyFingerprint) {
      return cachedProdSigner;
    }
    const signer = await HubSigner.fromPkcs8Base64(rawPkcs8, env.ANIMUS_HUB_SIGNING_KEY_ID);
    cachedProdSigner = signer;
    cachedProdSignerFingerprint = keyFingerprint;
    return signer;
  }

  // Fail-closed by default: ephemeral keys are ONLY allowed when explicit unsafe dev mode is active.
  if (isUnsafeDevNoAuthEnabled(env)) {
    if (!cachedDevSigner) {
      cachedDevSigner = await HubSigner.generateEphemeral();
    }
    return cachedDevSigner;
  }

  return null;
}

export async function requireHubSigner(env: {
  ENVIRONMENT?: string;
  ANIMUS_HUB_SIGNING_KEY_PKCS8?: string;
  ANIMUS_HUB_SIGNING_KEY_ID?: string;
  ANIMUS_DEV_UNSAFE_NO_AUTH?: string;
}): Promise<HubSigner> {
  const signer = await resolveHubSigner(env);
  if (!signer) {
    throw new Error(
      "Fail-closed: ANIMUS_HUB_SIGNING_KEY_PKCS8 (Ed25519 PKCS#8) is not configured",
    );
  }
  return signer;
}
