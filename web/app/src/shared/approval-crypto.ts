import {
  EXTENSIONS,
  type ApprovalAttestation,
  type ApprovalAttestationPayload,
  type ApprovalChallenge,
  type StreamResponse,
} from "./a2a.ts";

export const APPROVAL_ATTESTATION_DOMAIN = "animus-approval-attestation-v1\n";

const textEncoder = new TextEncoder();
const toArrayBuffer = (bytes: Uint8Array): ArrayBuffer => {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
};

export const utf8ToBytes = (value: string): Uint8Array => textEncoder.encode(value);

export function base64Encode(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.byteLength; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary);
}

export function base64Decode(input: string): Uint8Array {
  const binary = atob(input.replace(/\s+/g, ""));
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i);
  return out;
}

export const base64UrlEncode = (bytes: Uint8Array): string =>
  base64Encode(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");

export function base64UrlDecode(input: string): Uint8Array {
  const padded = input.replace(/-/g, "+").replace(/_/g, "/");
  return base64Decode(padded + "=".repeat((4 - (padded.length % 4)) % 4));
}

export async function sha256Hex(data: Uint8Array | string): Promise<string> {
  const bytes = typeof data === "string" ? utf8ToBytes(data) : data;
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", toArrayBuffer(bytes)));
  let hex = "";
  for (let i = 0; i < digest.byteLength; i++) hex += digest[i]!.toString(16).padStart(2, "0");
  return hex;
}

export function canonicalizeJson(value: unknown): string {
  if (value === null || typeof value === "boolean" || typeof value === "string") return JSON.stringify(value);
  if (typeof value === "number") {
    if (!Number.isFinite(value)) throw new Error("RFC 8785 JCS does not allow non-finite numbers");
    return Object.is(value, -0) ? "0" : JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((item) => (item === undefined ? "null" : canonicalizeJson(item))).join(",")}]`;
  }
  if (typeof value === "object") {
    const obj = value as Record<string, unknown>;
    const keys = Object.keys(obj).filter((k) => obj[k] !== undefined).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalizeJson(obj[k])}`).join(",")}}`;
  }
  throw new Error(`Unsupported JCS value type: ${typeof value}`);
}

export const buildApprovalAttestationTranscript = (payload: ApprovalAttestationPayload): string =>
  `${APPROVAL_ATTESTATION_DOMAIN}${canonicalizeJson(payload)}`;

export function extractApprovalChallenge(payload: StreamResponse): ApprovalChallenge | null {
  if (!("statusUpdate" in payload)) return null;
  const { status } = payload.statusUpdate;
  if (status.state !== "TASK_STATE_INPUT_REQUIRED" || !Array.isArray(status.message?.parts)) return null;
  for (const part of status.message.parts) {
    if (part.mediaType !== EXTENSIONS.MEDIA_TYPE_APPROVAL_CHALLENGE || !("data" in part) || !part.data || typeof part.data !== "object") continue;
    const c = part.data as Partial<ApprovalChallenge>;
    if (
      typeof c.approvalId === "string" && typeof c.taskId === "string" &&
      typeof c.diffSha256 === "string" && typeof c.nonce === "string" &&
      typeof c.action === "string" && typeof c.expiresAt === "string"
    ) {
      return {
        approvalId: c.approvalId,
        taskId: c.taskId,
        lane: c.lane ?? "guarded",
        channel: c.channel === "dev" ? "dev" : "stable",
        action: c.action,
        summary: c.summary ?? c.action,
        diffSha256: c.diffSha256,
        diffPreview: c.diffPreview,
        expiresAt: c.expiresAt,
        nonce: c.nonce,
      };
    }
  }
  return null;
}

export async function verifyEd25519(pubKeyRaw: Uint8Array, signature: Uint8Array, message: Uint8Array): Promise<boolean> {
  if (pubKeyRaw.byteLength !== 32 || signature.byteLength !== 64) return false;
  const algos: Array<AlgorithmIdentifier | EcKeyImportParams> = [
    { name: "Ed25519" },
    { name: "NODE-ED25519", namedCurve: "NODE-ED25519" },
  ];
  for (const algo of algos) {
    try {
      const key = await crypto.subtle.importKey("raw", toArrayBuffer(pubKeyRaw), algo, false, ["verify"]);
      return await crypto.subtle.verify(typeof algo === "string" ? algo : { name: algo.name }, key, toArrayBuffer(signature), toArrayBuffer(message));
    } catch {}
  }
  return false;
}

export async function verifyApprovalAttestationWithPublicKey(
  attestation: ApprovalAttestation,
  pubKeyRaw: Uint8Array,
  expectedKeyId?: string,
): Promise<boolean> {
  if (attestation.alg !== "EdDSA" || (expectedKeyId && attestation.keyId !== expectedKeyId)) return false;
  let sigBytes: Uint8Array;
  try { sigBytes = base64UrlDecode(attestation.signature); } catch { return false; }
  return verifyEd25519(pubKeyRaw, sigBytes, utf8ToBytes(buildApprovalAttestationTranscript(attestation.payload)));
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

  static async fromPkcs8Base64(pkcs8Base64: string, keyId?: string): Promise<HubSigner> {
    const clean = pkcs8Base64.replace(/-----BEGIN [A-Z ]+-----/g, "").replace(/-----END [A-Z ]+-----/g, "").replace(/\s+/g, "");
    const priv = await crypto.subtle.importKey("pkcs8", toArrayBuffer(base64Decode(clean)), { name: "Ed25519" }, true, ["sign"]);
    const jwk = (await crypto.subtle.exportKey("jwk", priv)) as JsonWebKey;
    const pubJwk: JsonWebKey = { kty: jwk.kty, crv: jwk.crv, x: jwk.x, ext: true };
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

  getPublicKeyInfo(): HubPublicKeyInfo {
    return this.info;
  }

  async signApprovalAttestation(payload: ApprovalAttestationPayload): Promise<ApprovalAttestation> {
    const sigBuf = await crypto.subtle.sign({ name: "Ed25519" }, this.privateKey, toArrayBuffer(utf8ToBytes(buildApprovalAttestationTranscript(payload))));
    return { payload, keyId: this.info.hubKeyId, alg: "EdDSA", signature: base64UrlEncode(new Uint8Array(sigBuf)) };
  }

  async verifyApprovalAttestation(attestation: ApprovalAttestation): Promise<boolean> {
    if (attestation.keyId !== this.info.hubKeyId || attestation.alg !== "EdDSA") return false;
    let sigBytes: Uint8Array;
    try { sigBytes = base64UrlDecode(attestation.signature); } catch { return false; }
    return crypto.subtle.verify({ name: "Ed25519" }, this.publicKey, toArrayBuffer(sigBytes), toArrayBuffer(utf8ToBytes(buildApprovalAttestationTranscript(attestation.payload))));
  }
}
