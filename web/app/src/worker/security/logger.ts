/**
 * Layer 5 Security: Structured JSON logging with recursive secret/token redaction.
 */

const SENSITIVE_KEY_PATTERN =
  /^(authorization|cf-access-client-secret|cf-access-jwt-assertion|cookie|set-cookie|ws-ticket|ticket|token|secret|password|credentials|privatekey|private_key|pkcs8|prompt|sig|signature|popsignature|pop_signature|apikey|api_key|access_token|accesstoken|client_secret|clientsecret|signing_key|signingkey|hubkey|hub_key|ciphertext|ciphertextb64|ciphertext_b64|nonceb64|nonce_b64|plaintext)$/i;

export function redactSensitiveData(value: unknown, depth = 0): unknown {
  if (depth > 8) return "[TRUNCATED]";
  if (value === null || value === undefined) return value;
  if (typeof value === "string") {
    if (/^Bearer\s+\S+/i.test(value)) return "Bearer [REDACTED]";
    if (value.includes("animus-ticket.")) {
      return value.replace(/animus-ticket\.[^\s,]+/g, "animus-ticket.[REDACTED]");
    }
    return value;
  }
  if (Array.isArray(value)) {
    return value.map((item) => redactSensitiveData(item, depth + 1));
  }
  if (typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (SENSITIVE_KEY_PATTERN.test(k)) {
        out[k] = "[REDACTED]";
      } else {
        out[k] = redactSensitiveData(v, depth + 1);
      }
    }
    return out;
  }
  return value;
}

export function logSecure(
  level: "info" | "warn" | "error",
  event: string,
  meta: Record<string, unknown> = {},
): void {
  const safeEntry = {
    ts: new Date().toISOString(),
    level,
    event,
    ...(redactSensitiveData(meta) as Record<string, unknown>),
  };
  const line = JSON.stringify(safeEntry);
  if (level === "error") {
    console.error(line);
  } else if (level === "warn") {
    console.warn(line);
  } else {
    console.log(line);
  }
}
