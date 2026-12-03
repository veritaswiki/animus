# ADR-003: Deep Modules for Desktop GPU UI and Cloudflare Web Platform

- **Status**: Accepted
- **Date**: 2026-12-03
- **Scope**: `desktop/internal/{uiapp,daemon,widget}/`, `web/app/`, `web/docs/`, `web/shared/`

---

## Context

Both client/edge platforms maintained clean high-level architecture (pure-Go zero-CGO desktop; zero-bundler, zero-CDN Cloudflare Workers + native ESM SPA) but accumulated severe file-level god objects, duplicated styling tokens, and subtle runtime bugs:

1. **Desktop (`desktop/internal/uiapp/studio.go`, 1,480 LOC + `inspector.go`, 489 LOC)**:
   - `*Studio` bundled 42 fields and 39 methods spanning 6 orthogonal responsibilities (showcase fixtures, GPU layout rendering, state reduction, 9 detached network goroutines, offline simulation, OS/PTY/Updater lifecycle).
   - Design tokens (`theme.go` `Radius`/`Spacing`) had zero callers while 77 `FontSize`, 68 `Gap`, 34 `Padding`, 31 `Radius`, 41 `Alpha`, and 34 badge styles were hard-coded inline.
   - Real concurrency & lifecycle bugs: `handleWidgetAction` read `s.connMode` without synchronization from a `widget://` goroutine (data race); SSE died silently with zero reconnect backoff; `selectFleetTarget` leaked prior SSE streams; `Close()` left 8 detached goroutines running; `widget.Host.Spawn` leaked overwritten `*mygo.WebView` instances; per-frame SHA-256 ran at 60fps; markdown `animus-card` fences collided on static key `"fence-card"`.
   - `daemon/client.go` duplicated HTTP request/auth/error/decode pipelines 3 times.
2. **Web App (`web/app/src/` & `web/app/public/`) and Docs (`web/docs/`)**:
   - Three backend God-Files: `harness-session-do.ts` (1,489 LOC), `worker/index.ts` (1,171 LOC), `registry-do.ts` (872 LOC; single 653-LOC `fetch()`).
   - JSON-RPC vs HTTP+JSON vs Console WS A2A dispatch diverged on `skill` extraction, `historyLength` validation, and `SubscribeToTask` streaming flags; `jsonResponse`/`formatA2aError`/ETag helpers were duplicated 3–4 times.
   - Durable Object SQLite GC leaks: `HarnessSessionDO.alarm()` ran once at WS connect and never swept expired `stream_buffer` or zombie `inflight_calls`; `RegistryDO` never swept expired `enrollment_tokens` and lacked an `audit_logs(ts)` index.
   - Frontend SPA (`public/app.js`, 1,016 LOC) rebuilt the entire chat DOM and all Tier 2 iframes on every message while `public/genui.js` registered an unbounded `window.addEventListener("message")` per iframe (O(N²) listener leak) and duplicated `src/shared/genui.ts`.
   - Design system fragmentation: 4 duplicated dark-theme CSS variable blocks across `web/app` and `web/docs`, drifting palette/radius values, 2 divergent `favicon.svg` files, and a broken dark-mode toggle in `app.js`.

## Decision

### 1. Desktop: Same-Package Deep-Module Split + Stateless MyGo UI Primitives

Keep the existing 6-package Go DAG intact (zero unnecessary sub-packages or event-bus frameworks) and decompose `desktop/internal/uiapp/` into cohesive files (`<= 460 LOC` each):

- `tokens.go`: Single design-token source (`Space`, `Radius`, `Font`, `Alpha`, `Tone`, merged light/dark theme & channel palette). Only `tokens.go` may call `ui.Hex()`.
- `components.go`: 6 stateless pure-function MyGo components (`surfaceCard`, `toneBadge`/`channelBadge`, `selectableCard`, `dangerButton`, `sectionLabel`/`emptyStateCard`, `statusBanner` for structured info/warning/error notices). Strict MyGo v0.9.1 compliance: zero `ui.Element`/`*ui.Context` stored in structs, explicit `c.Key(...)` everywhere.
- `studio.go`: `*Studio` core definition, lifecycle (`AttachWindow`, `Close`, `RunOnUI`, `runAsync` bound to root `appCtx`), root `View`. Delete mirrored `s.connMode` (read thread-safe `s.client.Mode()`).
- `chrome.go`: Pure layout views (`renderTitleBar`, `renderLeftRail`, `renderCenterCanvas`, `renderComposer`, `renderTier2WidgetCard`) with zero `go func()` network calls inside render paths.
- `actions.go`: Event reduction (`ApplyStreamEvent` including `unit_rework_issued` and `dag_node_updated`), single `sseLoop` with exponential backoff (`1s -> 30s`) and target-switch cancellation, async daemon/A2A commands, and offline fallback.
- `showcase.go`: Isolated offline showcase fixtures (removed from `studio.go`).
- `cards.go` & `inspector.go`: Pre-computed/cached diff hashes (zero per-frame SHA-256), unique fence keys (fixing `"fence-card"` collision), bounded `CardRenderState` eviction, per-session `ContextMeter`.
- `daemon/client.go`: Unify 3 HTTP paths into single `doHTTPJSON`, fix `/api/v1/artifacts/{id}/action` (`actionId`), align approval requests (`diffSha256`, `nonce`), and verify channel health atomically.
- `widget/host.go`: Destroy superseded `*mygo.WebView` and `byPage` entries in `Spawn`, delete dead `onResize`, return full 64-hex SHA-256, harden CSP (`form-action 'none'; base-uri 'none'; object-src 'none'`), and escape `</script>` in inline template injection.

### 2. Web Platform: Native TypeScript/ESM Modular Decomposition + Unified `web/shared/`

Preserve the **Zero-Bundler, Zero-CDN, Zero-Framework** philosophy (rejecting Hono/Zod/Drizzle/Vite/React via Deletion Test):

- **Shared Web Design System & Policy (`web/shared/`)**:
  - `web/shared/tokens.css`: Unified light/dark CSS custom properties (eliminating 4× dark-block duplication), canonical `dev`/`stable` semantic tokens, radii, and slate surfaces.
  - `web/shared/favicon.svg`: Single brand favicon shared by `web/app` and `web/docs`.
  - `web/shared/theme.js`: Unified `localStorage` + `matchMedia` theme switcher fixing `app.js` dark-mode first-click bug.
  - `web/shared/genui-policy.js`: Single Tier 2 sandbox/CSP/validation/srcdoc policy shared by Worker TS and Browser JS (copied into `dist/` by build scripts).
- **Worker & Durable Objects (`web/app/src/worker/`)**:
  - Split `security/ssrf.ts` into `security/{ssrf,headers,logger,env}.ts` (`isProductionEnv` shared by `access.ts` and `crypto.ts`).
  - Extract `worker/http.ts` (`jsonResponse`, single top-level `applySecurityHeaders`, ETag/304 helper) and `worker/routes/{a2a,api,well-known}.ts` with unified `dispatchA2aRequest()` eliminating JSON-RPC vs HTTP+JSON drift.
  - Decompose `harness-session-do.ts` (`session/{schema,approval,relay-bridge}.ts`) and `registry-do.ts` (`registry/{schema,enrollment,acl,tickets}.ts`); schedule periodic `alarm()` GC for `stream_buffer` + `inflight_calls`, sweep `enrollment_tokens`, index `audit_logs(ts)`, and route `handleConsoleMessage` through shared A2A validation.
- **Browser SPA (`web/app/public/`)**:
  - Replace per-iframe `window.addEventListener("message")` in `genui.js` with **one** top-level delegated listener backed by `Map<HTMLIFrameElement, handler>` with `iframe.isConnected` cleanup.
  - Switch chat stream rendering to append-only updates so active Tier 2 iframes are never torn down on new messages.
  - Split `app.js` into native ESM modules (`store.js`, `api.js`, `ws.js`, `views/{fleet,chat,inspector}.js`, lazy-loaded `demo-fixtures.js`), remove inline `style=` in `index.html` and `web/docs` pages, and resolve `state.fleetWs`.

## Alternatives Considered (Deletion Test)

- **Rejected (Desktop)**: Splitting `internal/uiapp` into 4 Go packages with interface/EventBus glue, or wrapping MyGo views in stateful builder structs (violates MyGo v0.9.1 immediate-mode philosophy and adds >20 glue interfaces).
- **Rejected (Web)**: Introducing Hono + Zod + Drizzle ORM or Vite + React + Tailwind (breaks zero-dependency Node 22 native testing and multiplies supply-chain and CI complexity).

## Consequences

- **Positive**: Every Go and TS/JS production file stays cohesive and below the `arch-check.sh` file-size ratchet (`<= 650 LOC` for Desktop Go, `<= 600 LOC` for Web TS/JS).
- **Positive**: Zero data races under `go test -race`, automatic SSE recovery, zero iframe listener/WebView leaks, and visual consistency across Desktop, Web App, and Docs.
