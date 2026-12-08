export interface SsrfCheckResult {
  ok: boolean;
  reason?: string;
}

function parseIpv4Octets(hostname: string): [number, number, number, number] | null {
  const parts = hostname.split(".");
  if (parts.length !== 4) return null;
  const nums: number[] = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    if (part.length > 1 && part.startsWith("0")) return null;
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) return null;
    nums.push(n);
  }
  return [nums[0]!, nums[1]!, nums[2]!, nums[3]!];
}

function isPrivateIpv4(octets: [number, number, number, number]): string | null {
  const [a, b, c] = octets;
  if (a === 0) return "0.0.0.0/8 unspecified network";
  if (a === 10) return "10.0.0.0/8 private RFC1918 network";
  if (a === 127) return "127.0.0.0/8 loopback network";
  if (a === 169 && b === 254) return "169.254.0.0/16 link-local/metadata network";
  if (a === 172 && b >= 16 && b <= 31) return "172.16.0.0/12 private RFC1918 network";
  if (a === 192 && b === 0 && c === 0) return "192.0.0.0/24 IETF protocol assignments network";
  if (a === 192 && b === 0 && c === 2) return "192.0.2.0/24 TEST-NET-1 documentation network";
  if (a === 192 && b === 168) return "192.168.0.0/16 private RFC1918 network";
  if (a === 100 && b >= 64 && b <= 127) return "100.64.0.0/10 CGNAT/Tailscale private network";
  if (a === 198 && (b === 18 || b === 19)) return "198.18.0.0/15 benchmark network";
  if (a === 198 && b === 51 && c === 100) return "198.51.100.0/24 TEST-NET-2 documentation network";
  if (a === 203 && b === 0 && c === 113) return "203.0.113.0/24 TEST-NET-3 documentation network";
  if (a >= 224) return "224.0.0.0/4 multicast/reserved network";
  return null;
}

function parseIpv6SegmentGroup(raw: string): number[] | null {
  if (raw === "") return [];
  const parts = raw.split(":");
  const out: number[] = [];
  for (let i = 0; i < parts.length; i += 1) {
    const part = parts[i]!;
    if (part.includes(".")) {
      if (i !== parts.length - 1) return null;
      const v4 = parseIpv4Octets(part);
      if (!v4) return null;
      out.push(((v4[0] << 8) | v4[1]) & 0xffff, ((v4[2] << 8) | v4[3]) & 0xffff);
    } else {
      if (!/^[0-9a-f]{1,4}$/.test(part)) return null;
      out.push(Number.parseInt(part, 16));
    }
  }
  return out;
}

function parseIpv6Hextets(host: string): [number, number, number, number, number, number, number, number] | null {
  const halves = host.split("::");
  if (halves.length > 2) return null;
  if (halves.length === 1) {
    const full = parseIpv6SegmentGroup(halves[0]!);
    if (!full || full.length !== 8) return null;
    return full as [number, number, number, number, number, number, number, number];
  }
  if (halves[0]!.includes(".")) return null;
  const left = parseIpv6SegmentGroup(halves[0]!);
  const right = parseIpv6SegmentGroup(halves[1]!);
  if (!left || !right) return null;
  const missing = 8 - (left.length + right.length);
  if (missing < 1) return null;
  const merged = [...left, ...new Array<number>(missing).fill(0), ...right];
  return merged as [number, number, number, number, number, number, number, number];
}

function hextetsToIpv4(hi: number, lo: number): [number, number, number, number] {
  return [(hi >> 8) & 0xff, hi & 0xff, (lo >> 8) & 0xff, lo & 0xff];
}

function isPrivateIpv6(rawHost: string): string | null {
  const hasOpen = rawHost.startsWith("[");
  const hasClose = rawHost.endsWith("]");
  if (hasOpen !== hasClose) return "malformed IPv6 bracket notation";
  const host = (hasOpen ? rawHost.slice(1, -1) : rawHost).toLowerCase();
  if (!host.includes(":")) return hasOpen ? "malformed IPv6 address" : null;
  if (host.includes("%")) return "IPv6 zone identifier is forbidden";
  const h = parseIpv6Hextets(host);
  if (!h) return "malformed IPv6 address";
  const z6 = h[0] === 0 && h[1] === 0 && h[2] === 0 && h[3] === 0 && h[4] === 0 && h[5] === 0;
  if (z6 && h[6] === 0 && h[7] === 0) return "IPv6 unspecified address";
  if (z6 && h[6] === 0 && h[7] === 1) return "IPv6 loopback address";
  if (h[0] === 0 && h[1] === 0 && h[2] === 0 && h[3] === 0 && h[4] === 0 && h[5] === 0xffff) {
    const r = isPrivateIpv4(hextetsToIpv4(h[6], h[7]));
    return r ? `IPv4-mapped ${r}` : "IPv4-mapped IPv6 address";
  }
  if (h[0] === 0 && h[1] === 0 && h[2] === 0 && h[3] === 0 && h[4] === 0xffff && h[5] === 0) {
    const r = isPrivateIpv4(hextetsToIpv4(h[6], h[7]));
    return r ? `IPv4-translated ${r}` : "IPv4-translated IPv6 address";
  }
  if (z6) {
    const r = isPrivateIpv4(hextetsToIpv4(h[6], h[7]));
    return r ? `IPv4-compatible ${r}` : "IPv4-compatible IPv6 address";
  }
  if (h[0] === 0x2002) return "2002::/16 IPv6 6to4 tunnel address";
  if (h[0] === 0x2001 && h[1] === 0x0000) return "2001::/32 IPv6 Teredo tunnel address";
  if (h[0] === 0x2001 && h[1] === 0x0db8) return "2001:db8::/32 IPv6 documentation address";
  if (h[0] === 0x0064 && h[1] === 0xff9b && h[2] === 0 && h[3] === 0 && h[4] === 0 && h[5] === 0) return "64:ff9b::/96 IPv6 NAT64 address";
  if (h[0] === 0x0064 && h[1] === 0xff9b && h[2] === 0x0001) return "64:ff9b:1::/48 IPv6 NAT64 local-use address";
  if (h[0] === 0x0100 && h[1] === 0 && h[2] === 0 && h[3] === 0) return "100::/64 IPv6 discard-only address";
  if ((h[0] & 0xfe00) === 0xfc00) return "fc00::/7 IPv6 unique local address";
  if ((h[0] & 0xffc0) === 0xfe80) return "fe80::/10 IPv6 link-local address";
  if ((h[0] & 0xffc0) === 0xfec0) return "fec0::/10 IPv6 site-local address";
  if ((h[0] & 0xff00) === 0xff00) return "ff00::/8 IPv6 multicast address";
  return null;
}

export function validateSafeExternalUrl(rawUrl: string): SsrfCheckResult {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return { ok: false, reason: "Malformed URL" };
  }

  if (parsed.protocol !== "https:") {
    return { ok: false, reason: `Only https: URLs are permitted (got '${parsed.protocol}')` };
  }
  if (parsed.username || parsed.password) {
    return { ok: false, reason: "Embedded URL credentials are forbidden" };
  }

  const rawHostname = parsed.hostname.toLowerCase();
  if (!rawHostname || rawHostname.startsWith(".") || rawHostname.includes("..")) {
    return { ok: false, reason: "Malformed URL hostname with empty DNS label" };
  }
  const hostname = rawHostname.replace(/\.$/, "");
  if (!hostname) {
    return { ok: false, reason: "URL hostname is empty" };
  }

  if (
    hostname === "localhost" ||
    hostname.endsWith(".localhost") ||
    hostname.endsWith(".local") ||
    hostname.endsWith(".internal") ||
    hostname.endsWith(".arpa") ||
    hostname === "metadata" ||
    hostname === "metadata.goog" ||
    hostname === "metadata.google.internal" ||
    hostname === "metadata.azure.internal"
  ) {
    return { ok: false, reason: `Forbidden local/internal hostname '${hostname}'` };
  }

  if (/^(?:0x[0-9a-f]+|\d+)$/i.test(hostname)) {
    return { ok: false, reason: "Numeric/hex obfuscated IP hostnames are forbidden" };
  }

  const ipv4 = parseIpv4Octets(hostname);
  if (ipv4) {
    const blocked = isPrivateIpv4(ipv4);
    if (blocked) {
      return { ok: false, reason: `SSRF blocked: target resolves to ${blocked}` };
    }
  }

  const ipv6Blocked = isPrivateIpv6(hostname);
  if (ipv6Blocked) {
    return { ok: false, reason: `SSRF blocked: target resolves to ${ipv6Blocked}` };
  }

  if (!hostname.includes(".") && !hostname.includes(":")) {
    return { ok: false, reason: "Single-label internal hostnames are forbidden" };
  }

  return { ok: true };
}
