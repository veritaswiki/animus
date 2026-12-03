package widget

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/egoist/mygo"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func TestSanitizeIDProducesDNSLabel(t *testing.T) {
	cases := map[string]string{
		"UI_Art_01J9ABC": "ui-art-01j9abc",
		"123-demo":       "w-123-demo",
		"   ":            "w-animus",
		"w--multi___id":  "w-multi-id",
	}
	for in, want := range cases {
		if got := SanitizeID(in); got != want {
			t.Errorf("SanitizeID(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestWidgetProtocolHostIsolationCSPResizeAndAction(t *testing.T) {
	host := NewHost()
	var gotArtifact string
	var gotPayload []byte

	entry, err := host.Spawn("ui-art-sparkline", protocol.Tier2Widget{
		Kind:        protocol.Tier2KindHtmlWidget,
		Title:       "Latency Sparkline",
		HTML:        `<svg viewBox="0 0 120 40"><path d="M0 30 L60 12 L120 18"/></svg>`,
		MaxHeightPx: protocol.Ptr(uint32(220)),
		Summary:     "Latency sparkline",
	}, func(artifactID string, payload []byte) {
		gotArtifact = artifactID
		gotPayload = append([]byte(nil), payload...)
	})
	if err != nil {
		t.Fatalf("Spawn safe widget failed: %v", err)
	}

	// 1. Cross-widget host spoof MUST be rejected with 404.
	spoofReq := httptest.NewRequest(http.MethodGet, "widget://other-widget/", nil)
	spoofRec := httptest.NewRecorder()
	host.ServeHTTPForEntry(spoofRec, spoofReq, entry, nil, nil)
	if spoofRec.Code != http.StatusNotFound {
		t.Fatalf("cross-widget spoof returned %d, want 404", spoofRec.Code)
	}

	// 2. Valid GET / returns HTML with strict offline CSP header.
	getReq := httptest.NewRequest(http.MethodGet, "widget://"+entry.ID+"/", nil)
	getRec := httptest.NewRecorder()
	host.ServeHTTPForEntry(getRec, getReq, entry, nil, nil)
	if getRec.Code != http.StatusOK {
		t.Fatalf("GET / returned %d, want 200", getRec.Code)
	}
	if csp := getRec.Header().Get("Content-Security-Policy"); csp != StrictCSP {
		t.Fatalf("unexpected CSP header: %q", csp)
	}
	if !strings.Contains(getRec.Body.String(), "<svg viewBox=") {
		t.Fatalf("expected SVG body, got %q", getRec.Body.String())
	}

	// 3. POST /_animus/resize clamps height into [80, 2400].
	var appliedHeight float32
	resizeReq := httptest.NewRequest(http.MethodPost, "widget://"+entry.ID+"/_animus/resize", bytes.NewBufferString(`{"height":9999}`))
	resizeRec := httptest.NewRecorder()
	host.ServeHTTPForEntry(resizeRec, resizeReq, entry, nil, func(e *Entry, h float32) {
		appliedHeight = h
		e.Height = h
	})
	if resizeRec.Code != http.StatusNoContent || appliedHeight != maxHeight {
		t.Fatalf("resize got code=%d height=%v, want 204 & %v", resizeRec.Code, appliedHeight, maxHeight)
	}

	// 4. POST /_animus/action delivers payload to callback.
	actBody := `{"cmd":"inspect_span","span_id":"sp-7"}`
	actReq := httptest.NewRequest(http.MethodPost, "widget://"+entry.ID+"/_animus/action", bytes.NewBufferString(actBody))
	actRec := httptest.NewRecorder()
	host.ServeHTTPForEntry(actRec, actReq, entry, nil, nil)
	if actRec.Code != http.StatusAccepted {
		t.Fatalf("action returned %d, want 202", actRec.Code)
	}
	if gotArtifact != "ui-art-sparkline" || string(gotPayload) != actBody {
		t.Fatalf("unexpected action dispatch: artifact=%q payload=%q", gotArtifact, string(gotPayload))
	}

	// 5. CaptureSelfCheck works deterministically even in headless mode and returns full 64-char SHA-256 hex.
	capRes, err := host.CaptureSelfCheck(entry)
	if err != nil || capRes.Bytes == 0 || len(capRes.SHA256) != 64 {
		t.Fatalf("CaptureSelfCheck failed (want 64-char hex sha256): res=%+v err=%v", capRes, err)
	}
}

func TestSpawnRejectsUnsafeHTMLAndRendersUiTemplate(t *testing.T) {
	host := NewHost()
	if _, err := host.Spawn("bad-cdn", protocol.Tier2Widget{
		Kind:    protocol.Tier2KindHtmlWidget,
		Title:   "Bad CDN",
		HTML:    `<script src="https://evil.example/a.js"></script>`,
		Summary: "bad",
	}, nil); err == nil {
		t.Fatal("expected external HTTPS script widget to be rejected")
	}

	tplEntry, err := host.Spawn("tpl-dag", protocol.Tier2Widget{
		Kind:              protocol.Tier2KindUiTemplate,
		TemplateURI:       "ui://animus/dag-topology</script><script>alert(1)",
		Title:             "DAG Topology",
		StructuredContent: json.RawMessage(`{"nodes":4}`),
	}, nil)
	if err != nil {
		t.Fatalf("Spawn ui_template failed: %v", err)
	}
	if !strings.Contains(tplEntry.HTML, "ui://animus/dag-topology") {
		t.Fatalf("rendered ui_template missing template URI")
	}
	if strings.Contains(tplEntry.HTML, "</script><script>alert(1)") {
		t.Fatalf("BuildWidgetHTML failed to escape </script> inside inline script literal")
	}
	// Verify OriginalWidget preserves UiTemplate kind and StructuredContent for AttachWindow upgrades.
	orig := tplEntry.OriginalWidget()
	if orig.Kind != protocol.Tier2KindUiTemplate || orig.TemplateURI != tplEntry.TemplateURI || len(orig.StructuredContent) == 0 {
		t.Fatalf("OriginalWidget lost UiTemplate metadata: %+v", orig)
	}
}

func TestSpawnOverwriteCleansUpSupersededEntry(t *testing.T) {
	host := NewHost()
	var destroyed int
	host.destroyView = func(_ *mygo.WebView) {
		destroyed++
	}

	first, err := host.Spawn("dup-widget", protocol.Tier2Widget{
		Kind:    protocol.Tier2KindHtmlWidget,
		Title:   "First",
		HTML:    "<p>v1</p>",
		Summary: "first version",
	}, nil)
	if err != nil {
		t.Fatalf("first Spawn failed: %v", err)
	}
	// Attach synthetic non-nil WebView and Page pointers to exercise superseded-view disposal without a native GPU window.
	fakeView := &mygo.WebView{}
	fakePage := &mygo.Page{}
	first.View = fakeView
	first.page = fakePage
	host.mu.Lock()
	host.byPage[fakePage] = first
	host.mu.Unlock()

	second, err := host.Spawn("dup-widget", protocol.Tier2Widget{
		Kind:    protocol.Tier2KindHtmlWidget,
		Title:   "Second",
		HTML:    "<p>v2</p>",
		Summary: "second version",
	}, nil)
	if err != nil {
		t.Fatalf("second Spawn failed: %v", err)
	}
	if second.Title != "Second" {
		t.Fatalf("expected overwritten entry title Second, got %q", second.Title)
	}
	if destroyed != 1 {
		t.Fatalf("expected superseded WebView to be destroyed exactly once, got %d", destroyed)
	}
	host.mu.RLock()
	remainingPages := len(host.byPage)
	current := host.byID[first.ID]
	host.mu.RUnlock()
	if remainingPages != 0 {
		t.Fatalf("expected stale byPage entry removed on overwrite, got %d", remainingPages)
	}
	if current != second {
		t.Fatal("expected byID to point to replacement entry")
	}
}
