package widget

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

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

	// 5. CaptureSelfCheck works deterministically even in headless mode.
	capRes, err := host.CaptureSelfCheck(entry)
	if err != nil || capRes.Bytes == 0 || capRes.SHA256 == "" {
		t.Fatalf("CaptureSelfCheck failed: res=%+v err=%v", capRes, err)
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
		TemplateURI:       "ui://animus/dag-topology",
		Title:             "DAG Topology",
		StructuredContent: json.RawMessage(`{"nodes":4}`),
	}, nil)
	if err != nil {
		t.Fatalf("Spawn ui_template failed: %v", err)
	}
	if !strings.Contains(tplEntry.HTML, "ui://animus/dag-topology") {
		t.Fatalf("rendered ui_template missing template URI")
	}
}
