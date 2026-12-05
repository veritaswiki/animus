// Package widget hosts Tier 2 untrusted Generative UI cards inside embedded
// ui.WebView(PageOptions{Untrusted: true}) instances served over widget://<id>/.
package widget

import (
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"io"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/egoist/mygo"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

const (
	// StrictCSP locks untrusted Tier 2 widgets offline (zero external network/scripts/fonts/forms/objects).
	StrictCSP = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data: blob:; connect-src 'self'; font-src data:; form-action 'none'; base-uri 'none'; object-src 'none'"

	minHeight float32 = 80
	maxHeight float32 = 2400

	resizePreloadScript = `
window.addEventListener('DOMContentLoaded', () => {
  const report = () => {
    const h = Math.ceil(document.documentElement.scrollHeight || document.body.scrollHeight || 220);
    fetch('/_animus/resize', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ height: h })
    }).catch(() => {});
  };
  if (typeof ResizeObserver !== 'undefined') {
    new ResizeObserver(report).observe(document.documentElement);
  }
  report();
});`
)

// PushEvent carries host-to-widget targeted messages over Event.EmitPage (never broadcast).
type PushEvent struct {
	Type string `json:"type"`
	Data any    `json:"data,omitempty"`
}

// WidgetPushEvent is the targeted page-scoped event channel for Tier 2 widgets.
var WidgetPushEvent = mygo.NewEvent[PushEvent]("animus-widget-push")

// CaptureResult summarizes a WebView.CapturePage() visual self-check.
type CaptureResult struct {
	WidgetID   string    `json:"widget_id"`
	Bytes      int       `json:"bytes"`
	SHA256     string    `json:"sha256"`
	CapturedAt time.Time `json:"captured_at"`
	PNG        []byte    `json:"-"`
}

// Entry tracks one sandboxed Tier 2 widget and its optional live *mygo.WebView.
type Entry struct {
	mu                sync.RWMutex
	ID                string
	ArtifactID        string
	Kind              protocol.Tier2WidgetKind
	Title             string
	Summary           string
	TemplateURI       string
	RawHTML           string
	StructuredContent json.RawMessage
	HTML              string
	Height            float32
	View              *mygo.WebView
	page              *mygo.Page
	OnAction          func(artifactID string, payload []byte)
	LastCapture       *CaptureResult
}

// CurrentHeight returns the entry's current layout height safely across goroutines.
func (e *Entry) CurrentHeight() float32 {
	e.mu.RLock()
	defer e.mu.RUnlock()
	return e.Height
}

// SetHeight updates the entry's layout height safely across goroutines.
func (e *Entry) SetHeight(h float32) {
	e.mu.Lock()
	e.Height = h
	e.mu.Unlock()
}

// OriginalWidget reconstructs the validated Tier2Widget descriptor used to spawn this entry
// (preserving UiTemplate vs HtmlWidget kind when upgrading pre-window widgets in AttachWindow).
func (e *Entry) OriginalWidget() protocol.Tier2Widget {
	h := uint32(e.CurrentHeight())
	kind := e.Kind
	if kind == "" {
		if e.TemplateURI != "" {
			kind = protocol.Tier2KindUiTemplate
		} else {
			kind = protocol.Tier2KindHtmlWidget
		}
	}
	rawHTML := e.RawHTML
	if rawHTML == "" && kind == protocol.Tier2KindHtmlWidget {
		rawHTML = e.HTML
	}
	return protocol.Tier2Widget{
		Kind:              kind,
		TemplateURI:       e.TemplateURI,
		Title:             e.Title,
		StructuredContent: e.StructuredContent,
		HTML:              rawHTML,
		MaxHeightPx:       protocol.Ptr(h),
		Summary:           e.Summary,
	}
}

// Host owns the widget:// protocol handler and page->Entry authorization table.
type Host struct {
	mu          sync.RWMutex
	byPage      map[*mygo.Page]*Entry
	byID        map[string]*Entry
	win         *mygo.Window
	destroyView func(*mygo.WebView)
}

// NewHost initializes a new Tier 2 untrusted widget host.
func NewHost() *Host {
	return &Host{
		byPage: map[*mygo.Page]*Entry{},
		byID:   map[string]*Entry{},
	}
}

// AttachWindow binds the host window once created inside mygo.App.WhenReady.
func (h *Host) AttachWindow(win *mygo.Window) {
	h.mu.Lock()
	h.win = win
	h.mu.Unlock()
}

// SanitizeID normalizes an arbitrary artifact ID into a valid lowercase DNS label
// (Windows WebView2 requires lowercase a-z0-9- hostnames for custom schemes).
func SanitizeID(raw string) string {
	raw = strings.ToLower(strings.TrimSpace(raw))
	var b strings.Builder
	prevDash := false
	for _, r := range raw {
		isAlnum := (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9')
		if isAlnum {
			b.WriteRune(r)
			prevDash = false
		} else if !prevDash && b.Len() > 0 {
			b.WriteByte('-')
			prevDash = true
		}
		if b.Len() >= 56 {
			break
		}
	}
	out := strings.Trim(b.String(), "-")
	if out == "" {
		return "w-animus"
	}
	if out[0] >= '0' && out[0] <= '9' {
		out = "w-" + out
	}
	return out
}

// BuildWidgetHTML validates a Tier2Widget and converts either HtmlWidget or UiTemplate
// into a self-contained offline HTML document ready for widget://<id>/.
func BuildWidgetHTML(w protocol.Tier2Widget) (string, error) {
	if err := w.Validate(protocol.DefaultMaxInlineHeightPx); err != nil {
		return "", err
	}
	switch w.Kind {
	case protocol.Tier2KindHtmlWidget:
		return wrapDocumentIfFragment(w.Title, w.HTML), nil
	case protocol.Tier2KindUiTemplate:
		payload := string(w.StructuredContent)
		if strings.TrimSpace(payload) == "" {
			payload = "{}"
		}
		safeTemplateJS := marshalScriptSafeString(w.TemplateURI)
		doc := fmt.Sprintf(`<!doctype html>
<html>
<head>
<meta charset="utf-8">
<style>
:root { color-scheme: light dark; font-family: system-ui, -apple-system, sans-serif; }
html { scrollbar-gutter: stable; }
body { margin: 0; padding: 14px; background: transparent; color: light-dark(#161615, #eeede8); font-variant-numeric: tabular-nums slashed-zero; }
.hdr { display: flex; justify-content: space-between; align-items: center; gap: 8px; margin-bottom: 10px; min-width: 0; }
.hdr strong { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.badge { flex-shrink: 0; max-width: 45%%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 11px; padding: 2px 7px; border-radius: 6px; background: light-dark(#efece6, #22221f); color: light-dark(#62605a, #9b9991); border: 1px solid light-dark(#e2dfd7, #282824); }
pre { margin: 0; padding: 10px; border-radius: 8px; font-size: 12px; overflow: auto; background: light-dark(#f1efe9, #151513); border: 1px solid light-dark(#e2dfd7, #282824); font-variant-numeric: tabular-nums slashed-zero; }
.btn { margin-top: 10px; padding: 6px 12px; border-radius: 6px; border: 1px solid transparent; background: light-dark(#1d4ed8, #4f8cff); color: #fff; cursor: pointer; font-size: 12px; transition: transform 100ms cubic-bezier(0.23, 1, 0.32, 1); }
.btn:active { transform: scale(0.97); }
@media (prefers-reduced-motion: reduce) { .btn { transition: none; } .btn:active { transform: none; } }
</style>
</head>
<body>
  <div class="hdr">
    <strong>%s</strong>
    <span class="badge">%s</span>
  </div>
  <pre id="payload">%s</pre>
  <button class="btn" id="ping">Send Action to Daemon</button>
  <script>
    document.getElementById('ping').addEventListener('click', () => {
      fetch('/_animus/action', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ actionId: 'template_ack', template: %s })
      }).catch(() => {});
    });
    if (window.mygo && window.mygo.on) {
      window.mygo.on('animus-widget-push', (ev) => {
        const pre = document.getElementById('payload');
        pre.textContent = JSON.stringify(ev, null, 2);
      });
    }
  </script>
</body>
</html>`, html.EscapeString(w.Title), html.EscapeString(w.TemplateURI), html.EscapeString(payload), safeTemplateJS)
		return doc, nil
	default:
		return "", fmt.Errorf("unsupported Tier2Widget kind %q", w.Kind)
	}
}

// marshalScriptSafeString encodes a JSON string literal safe for inline <script> blocks
// (escaping "</" and "<!--" so untrusted strings can never break out of <script>).
func marshalScriptSafeString(s string) string {
	b, err := json.Marshal(s)
	if err != nil {
		return `""`
	}
	out := strings.ReplaceAll(string(b), "</", `<\/`)
	out = strings.ReplaceAll(out, "<!--", `<\!--`)
	return out
}

func wrapDocumentIfFragment(title, raw string) string {
	lower := strings.ToLower(strings.TrimSpace(raw))
	if strings.HasPrefix(lower, "<!doctype") || strings.HasPrefix(lower, "<html") {
		return raw
	}
	return fmt.Sprintf(`<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>%s</title>
<style>
:root { color-scheme: light dark; font-family: system-ui, -apple-system, sans-serif; }
body { margin: 0; padding: 14px; background: transparent; color: light-dark(#0f172a, #e2e8f0); }
</style>
</head>
<body>%s</body>
</html>`, html.EscapeString(title), raw)
}

// RegisterProtocol registers the widget:// custom protocol handler with MyGo.
// Must be called before creating windows.
func (h *Host) RegisterProtocol() error {
	if mygo.Protocol.IsHandled("widget") {
		return nil
	}
	return mygo.Protocol.HandleFunc("widget", func(w http.ResponseWriter, r *http.Request) {
		p := mygo.CallerPage(r.Context())
		h.mu.RLock()
		entry := h.byPage[p]
		win := h.win
		h.mu.RUnlock()

		h.ServeHTTPForEntry(w, r, entry, p, func(target *Entry, clamped float32) {
			if win != nil {
				win.Update(func() { target.SetHeight(clamped) })
			} else {
				target.SetHeight(clamped)
			}
		})
	})
}

// ServeHTTPForEntry enforces CallerPage + URL host isolation, strict CSP, resize clamping,
// and bounded action forwarding. Exported for deterministic unit testing.
func (h *Host) ServeHTTPForEntry(
	w http.ResponseWriter,
	r *http.Request,
	entry *Entry,
	callerPage *mygo.Page,
	applyResize func(entry *Entry, clamped float32),
) {
	// Strict dual check: caller page MUST match entry AND requested URL host MUST match entry.ID.
	if entry == nil || !strings.EqualFold(r.URL.Host, entry.ID) {
		http.NotFound(w, r)
		return
	}

	w.Header().Set("Content-Security-Policy", StrictCSP)
	w.Header().Set("X-Content-Type-Options", "nosniff")

	switch {
	case r.Method == http.MethodGet && (r.URL.Path == "/" || r.URL.Path == "/index.html" || r.URL.Path == ""):
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		_, _ = io.WriteString(w, entry.HTML)

	case r.Method == http.MethodPost && r.URL.Path == "/_animus/resize":
		body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 4<<10))
		if err != nil {
			http.Error(w, "resize payload too large", http.StatusRequestEntityTooLarge)
			return
		}
		var req struct {
			Height float32 `json:"height"`
		}
		if err := json.Unmarshal(body, &req); err != nil || req.Height <= 0 {
			http.Error(w, "invalid height", http.StatusBadRequest)
			return
		}
		clamped := min(max(req.Height, minHeight), maxHeight)
		if applyResize != nil {
			applyResize(entry, clamped)
		}
		w.WriteHeader(http.StatusNoContent)

	case r.Method == http.MethodPost && r.URL.Path == "/_animus/action":
		body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 64<<10))
		if err != nil {
			http.Error(w, "action payload too large", http.StatusRequestEntityTooLarge)
			return
		}
		if entry.OnAction != nil {
			entry.OnAction(entry.ArtifactID, body)
		}
		if callerPage != nil {
			_ = WidgetPushEvent.EmitPage(callerPage, PushEvent{
				Type: "action_ack",
				Data: map[string]any{"artifact_id": entry.ArtifactID, "bytes": len(body)},
			})
		}
		w.WriteHeader(http.StatusAccepted)

	default:
		http.NotFound(w, r)
	}
}

// Spawn creates a validated Tier 2 widget entry and—when a live *mygo.Window is attached—
// spawns an isolated ui.WebView(PageOptions{Untrusted: true}). Replacing an existing widget
// ID cleanly destroys the superseded *mygo.WebView and removes its stale page mapping.
// Must NOT be called inside view().
func (h *Host) Spawn(artifactID string, w protocol.Tier2Widget, onAction func(string, []byte)) (*Entry, error) {
	doc, err := BuildWidgetHTML(w)
	if err != nil {
		return nil, err
	}

	id := SanitizeID(artifactID)
	initialH := float32(240)
	if w.MaxHeightPx != nil && *w.MaxHeightPx > 0 {
		initialH = min(max(float32(*w.MaxHeightPx), minHeight), maxHeight)
	}

	entry := &Entry{
		ID:                id,
		ArtifactID:        artifactID,
		Kind:              w.Kind,
		Title:             w.Title,
		Summary:           w.Summary,
		TemplateURI:       w.TemplateURI,
		RawHTML:           w.HTML,
		StructuredContent: append(json.RawMessage(nil), w.StructuredContent...),
		HTML:              doc,
		Height:            initialH,
		OnAction:          onAction,
	}

	h.mu.RLock()
	win := h.win
	h.mu.RUnlock()

	if win != nil {
		wv, wErr := win.NewWebView(mygo.WebViewOptions{
			URL:               "widget://" + entry.ID + "/",
			BackgroundColor:   "light-dark(#ffffff, #18181b)",
			ScrollToContainer: true,
			Page: mygo.PageOptions{
				Untrusted:     true,
				PreloadScript: resizePreloadScript,
			},
		})
		if wErr != nil {
			return nil, fmt.Errorf("spawn untrusted webview %q: %w", entry.ID, wErr)
		}
		entry.View = wv
		entry.page = wv.Page()
	}

	var supersededView *mygo.WebView
	h.mu.Lock()
	if old, exists := h.byID[entry.ID]; exists && old != nil {
		if old.page != nil {
			delete(h.byPage, old.page)
		}
		if old.View != nil && old.View != entry.View {
			supersededView = old.View
		}
	}
	if entry.page != nil {
		h.byPage[entry.page] = entry
	}
	h.byID[entry.ID] = entry
	h.mu.Unlock()

	if supersededView != nil {
		h.disposeWebView(supersededView)
	}
	if win != nil {
		win.Invalidate()
	}
	return entry, nil
}

func (h *Host) disposeWebView(wv *mygo.WebView) {
	if wv == nil {
		return
	}
	if h.destroyView != nil {
		h.destroyView(wv)
		return
	}
	if !wv.IsDestroyed() {
		wv.Destroy()
	}
}

// Push sends a page-scoped event strictly to one Untrusted widget via EmitPage.
func (h *Host) Push(entry *Entry, ev PushEvent) error {
	if entry == nil || entry.View == nil {
		return errors.New("widget has no live webview")
	}
	return WidgetPushEvent.EmitPage(entry.View.Page(), ev)
}

// CaptureSelfCheck invokes entry.View.CapturePage() for visual self-verification
// and returns the canonical full 64-char lowercase hexadecimal SHA-256 digest.
func (h *Host) CaptureSelfCheck(entry *Entry) (*CaptureResult, error) {
	if entry == nil {
		return nil, errors.New("nil widget entry")
	}
	if entry.View == nil {
		// Headless/offline deterministic fallback checksum over validated HTML source.
		res := &CaptureResult{
			WidgetID:   entry.ID,
			Bytes:      len(entry.HTML),
			SHA256:     protocol.SHA256Hex([]byte(entry.HTML)),
			CapturedAt: time.Now().UTC(),
		}
		entry.LastCapture = res
		return res, nil
	}
	pngBytes, err := entry.View.CapturePage()
	if err != nil {
		return nil, err
	}
	res := &CaptureResult{
		WidgetID:   entry.ID,
		Bytes:      len(pngBytes),
		SHA256:     protocol.SHA256Hex(pngBytes),
		CapturedAt: time.Now().UTC(),
		PNG:        pngBytes,
	}
	entry.LastCapture = res
	return res, nil
}

// DestroyAll tears down all active embedded WebViews cleanly.
func (h *Host) DestroyAll() {
	h.mu.Lock()
	entries := make([]*Entry, 0, len(h.byID))
	for _, e := range h.byID {
		entries = append(entries, e)
	}
	h.byPage = map[*mygo.Page]*Entry{}
	h.byID = map[string]*Entry{}
	h.mu.Unlock()

	for _, e := range entries {
		if e.View != nil {
			h.disposeWebView(e.View)
		}
	}
}
