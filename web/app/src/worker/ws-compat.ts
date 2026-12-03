/**
 * WebSocket upgrade and hibernation helpers compatible with Cloudflare `workerd`
 * and Node 22 offline test runtimes.
 */

export function enablePingPongAutoResponse(ctx: DurableObjectState): void {
  const PairCtor = (
    globalThis as unknown as {
      WebSocketRequestResponsePair?: new (req: string, res: string) => WebSocketRequestResponsePair;
    }
  ).WebSocketRequestResponsePair;
  if (typeof ctx.setWebSocketAutoResponse === "function" && typeof PairCtor === "function") {
    ctx.setWebSocketAutoResponse(new PairCtor("ping", "pong"));
  }
}

export function createWebSocketPair(): { client: WebSocket; server: WebSocket } {
  const pair = new WebSocketPair();
  const client = pair[0];
  const server = pair[1];
  if (!client || !server) {
    throw new Error("WebSocketPair did not return two endpoints");
  }
  return { client, server };
}

export function createWebSocketUpgradeResponse(
  client: WebSocket,
  extraHeaders?: Record<string, string>,
): Response {
  const headers = new Headers(extraHeaders);
  try {
    return new Response(null, {
      status: 101,
      webSocket: client,
      headers,
    } as ResponseInit);
  } catch (err) {
    // Node.js undici Response forbids status 101; test adapters inspect the returned stub.
    if (err instanceof RangeError) {
      return {
        status: 101,
        ok: false,
        headers,
        webSocket: client,
      } as unknown as Response;
    }
    throw err;
  }
}

export const MAX_WS_ATTACHMENT_BYTES = 1024;
export const MAX_WS_FRAME_BYTES = 262144; // 256 KiB

const encoder = new TextEncoder();

export function serializeSmallAttachment(ws: WebSocket, attachment: unknown): void {
  const bytes = encoder.encode(JSON.stringify(attachment)).byteLength;
  if (bytes >= MAX_WS_ATTACHMENT_BYTES) {
    throw new Error(
      `WebSocket attachment size (${bytes} bytes) exceeds strict <1 KB hibernation cap`,
    );
  }
  ws.serializeAttachment(attachment);
}

/**
 * Extracts `animus-ticket.<ticket>` from `Sec-WebSocket-Protocol` header without touching URL query strings.
 */
export function parseWsTicketFromSubprotocol(request: Request): {
  ticket: string | null;
  hasAnimusProtocol: boolean;
} {
  const header = request.headers.get("sec-websocket-protocol");
  if (!header) {
    return { ticket: null, hasAnimusProtocol: false };
  }
  const protocols = header
    .split(",")
    .map((p) => p.trim())
    .filter((p) => p.length > 0);
  const hasAnimusProtocol = protocols.includes("animus-v1");
  const ticketProto = protocols.find((p) => p.startsWith("animus-ticket."));
  const ticket = ticketProto ? ticketProto.slice("animus-ticket.".length).trim() : null;
  return { ticket: ticket && ticket.length > 0 ? ticket : null, hasAnimusProtocol };
}
