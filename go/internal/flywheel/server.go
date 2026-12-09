package flywheel

import (
	"bytes"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"path"
	"strings"
	"sync"
	"time"

	"github.com/veritaswiki/animus/go/internal/kguard"
)

const (
	cockpitCSP           = "default-src 'self'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'"
	maxRequestBodyBytes  = 64 << 10
	maxRecentEvents      = 50
	defaultCPServerOwner = "cockpit-cp"
	defaultApproverOwner = "cockpit-approver"
)

type CockpitServer struct {
	cp         *ControlPlane
	cfg        ServerConfig
	mux        *http.ServeMux
	hub        *sseHub
	shutdownCh chan struct{}
	closeOnce  sync.Once
}

func ValidateListenAddr(addr string, allowNonLoopback bool) error {
	trimmed := strings.TrimSpace(addr)
	host, port, err := net.SplitHostPort(trimmed)
	if trimmed == "" || err != nil || strings.TrimSpace(port) == "" {
		return fmt.Errorf("invalid listen address %q", addr)
	}
	if !allowNonLoopback && !isLoopbackHost(host) {
		return fmt.Errorf("non-loopback listen address %q rejected", addr)
	}
	return nil
}

func isLoopbackHost(host string) bool {
	h := strings.TrimSpace(strings.Trim(host, "[]"))
	if strings.EqualFold(h, "localhost") {
		return true
	}
	ip := net.ParseIP(h)
	return ip != nil && ip.IsLoopback()
}

func NewCockpitServer(cp *ControlPlane, cfg ServerConfig) (*CockpitServer, error) {
	if cp == nil {
		return nil, errors.New("control plane is nil")
	}
	if strings.TrimSpace(cfg.ControlPlaneOwner) == "" {
		cfg.ControlPlaneOwner = defaultCPServerOwner
	}
	if strings.TrimSpace(cfg.ApproverOwner) == "" {
		cfg.ApproverOwner = defaultApproverOwner
	}
	s := &CockpitServer{
		cp:         cp,
		cfg:        cfg,
		mux:        http.NewServeMux(),
		hub:        &sseHub{subs: make(map[chan sseMessage]struct{})},
		shutdownCh: make(chan struct{}),
	}
	s.mux.HandleFunc("/healthz", s.handleHealthz)
	s.mux.HandleFunc("/favicon.ico", s.handleFavicon)
	s.mux.HandleFunc("/api/v1/flywheel/overview", s.handleOverview)
	s.mux.HandleFunc("/api/v1/flywheel/admit", s.handleAdmit)
	s.mux.HandleFunc("/api/v1/flywheel/approve", s.handleApprove)
	s.mux.HandleFunc("/api/v1/flywheel/events", s.handleEvents)
	s.mux.HandleFunc("/assets/", s.handleAssets)
	s.mux.HandleFunc("/", s.handleIndex)
	return s, nil
}

func (s *CockpitServer) Close() error {
	s.closeOnce.Do(func() { close(s.shutdownCh) })
	return nil
}

func (s *CockpitServer) Handler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Security-Policy", cockpitCSP)
		w.Header().Set("X-Content-Type-Options", "nosniff")
		w.Header().Set("X-Frame-Options", "DENY")
		w.Header().Set("Referrer-Policy", "no-referrer")
		if !s.isAllowedHost(r.Host) {
			writeJSONResp(w, http.StatusForbidden, apiError{Error: "host header rejected", Code: "DENY_HOST_MISMATCH"})
			return
		}
		s.mux.ServeHTTP(w, r)
	})
}

func (s *CockpitServer) isAllowedHost(hostHeader string) bool {
	trimmed := strings.TrimSpace(hostHeader)
	if trimmed == "" {
		return false
	}
	host := trimmed
	if h, _, err := net.SplitHostPort(trimmed); err == nil {
		host = h
	}
	if isLoopbackHost(host) {
		return true
	}
	if s.cfg.AllowNonLoopback && s.cfg.ListenAddr != "" {
		if cfgHost, _, err := net.SplitHostPort(s.cfg.ListenAddr); err == nil {
			return strings.EqualFold(strings.Trim(cfgHost, "[]"), strings.Trim(host, "[]"))
		}
	}
	return false
}

func (s *CockpitServer) checkWriteSecurity(w http.ResponseWriter, r *http.Request) bool {
	if strings.EqualFold(strings.TrimSpace(r.Header.Get("Sec-Fetch-Site")), "cross-site") {
		writeJSONResp(w, http.StatusForbidden, apiError{Error: "cross-site request rejected", Code: "DENY_ORIGIN_MISMATCH"})
		return false
	}
	if origin := strings.TrimSpace(r.Header.Get("Origin")); origin != "" {
		u, err := url.Parse(origin)
		if err != nil || (u.Scheme != "http" && u.Scheme != "https") || !s.isAllowedHost(u.Host) {
			writeJSONResp(w, http.StatusForbidden, apiError{Error: "origin rejected", Code: "DENY_ORIGIN_MISMATCH"})
			return false
		}
	}
	if s.cfg.AuthToken != "" {
		auth := strings.TrimSpace(r.Header.Get("Authorization"))
		if !strings.HasPrefix(auth, "Bearer ") {
			writeJSONResp(w, http.StatusUnauthorized, apiError{Error: "missing bearer token", Code: "DENY_UNAUTHORIZED"})
			return false
		}
		provided := strings.TrimSpace(strings.TrimPrefix(auth, "Bearer "))
		if subtle.ConstantTimeCompare([]byte(provided), []byte(s.cfg.AuthToken)) != 1 {
			writeJSONResp(w, http.StatusUnauthorized, apiError{Error: "invalid bearer token", Code: "DENY_UNAUTHORIZED"})
			return false
		}
	}
	return true
}

func (s *CockpitServer) handleHealthz(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	locks, lastSeq, owner := s.snapshotControlPlaneSummary()
	if r.Method == http.MethodHead {
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Cache-Control", "no-store")
		w.WriteHeader(http.StatusOK)
		return
	}
	writeJSONResp(w, http.StatusOK, HealthResponse{
		Status: "ok", Owner: owner, ActiveWriteLocks: len(locks), SSESubscribers: s.hub.count(), LastSeq: lastSeq,
	})
}

func (s *CockpitServer) handleFavicon(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	w.Header().Set("Cache-Control", "public, max-age=86400")
	w.WriteHeader(http.StatusNoContent)
}

func (s *CockpitServer) handleOverview(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	writeJSONResp(w, http.StatusOK, s.buildOverview())
}

func (s *CockpitServer) handleAdmit(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	if !s.checkWriteSecurity(w, r) {
		return
	}
	var req AdmitRequest
	if err := decodeStrictJSON(r.Body, &req); err != nil {
		writeJSONResp(w, http.StatusBadRequest, apiError{Error: err.Error(), Code: kguard.DenyMalformedInput})
		return
	}
	req.TaskID, req.Repo, req.Owner = strings.TrimSpace(req.TaskID), strings.TrimSpace(req.Repo), strings.TrimSpace(req.Owner)
	if req.Owner == "" {
		req.Owner = s.cfg.ControlPlaneOwner
	}
	if req.TaskID == "" || req.Repo == "" || len(req.WriteDomains) == 0 {
		writeJSONResp(w, http.StatusBadRequest, apiError{Error: "taskId, repo, and writeDomains are required", Code: kguard.DenyMalformedInput})
		return
	}
	if verdict := s.evaluateAdmissionGate(req); !verdict.IsAllow() {
		writeJSONResp(w, http.StatusForbidden, apiError{Error: verdict.Reason, Code: verdict.Code})
		return
	}
	rec, err := s.cp.AdmitTask(req.TaskID, req.Repo, req.Owner, req.WriteDomains)
	if err != nil {
		status, code := classifyControlPlaneError(err)
		writeJSONResp(w, status, apiError{Error: err.Error(), Code: code})
		return
	}
	s.broadcastOverview()
	writeJSONResp(w, http.StatusCreated, rec)
}

func (s *CockpitServer) handleApprove(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	if !s.checkWriteSecurity(w, r) {
		return
	}
	var req ApproveRequest
	if err := decodeStrictJSON(r.Body, &req); err != nil {
		writeJSONResp(w, http.StatusBadRequest, apiError{Error: err.Error(), Code: kguard.DenyMalformedInput})
		return
	}
	req.TaskID = strings.TrimSpace(req.TaskID)
	req.Action = strings.ToLower(strings.TrimSpace(req.Action))
	req.Approver = strings.TrimSpace(req.Approver)
	if req.Approver == "" {
		req.Approver = s.cfg.ApproverOwner
	}
	if req.TaskID == "" || (req.Action != "approve" && req.Action != "reject") {
		writeJSONResp(w, http.StatusBadRequest, apiError{Error: "taskId and action (approve|reject) are required", Code: kguard.DenyMalformedInput})
		return
	}
	var rec TaskRecord
	var err error
	if req.Action == "approve" {
		rec, err = s.cp.ApproveTask(req.TaskID, req.Approver, kguard.PolicyEvaluationRequest{
			Repo: strings.TrimSpace(req.Repo), PublicEgress: req.PublicEgress,
			ModifiedPaths: req.ModifiedPaths, Receipt: req.Receipt, NowUTC: time.Now().UTC().Format(time.RFC3339),
		})
	} else {
		reason := strings.TrimSpace(req.Reason)
		if reason == "" {
			reason = "rejected via cockpit"
		}
		rec, err = s.cp.Transition(Event{
			TaskID: req.TaskID, Repo: strings.TrimSpace(req.Repo), Type: "task.rejected",
			Owner: req.Approver, StateClass: ClassApprover, ToState: StateRejected, Reason: reason,
		})
	}
	if err != nil {
		status, code := classifyControlPlaneError(err)
		writeJSONResp(w, status, apiError{Error: err.Error(), Code: code})
		return
	}
	s.broadcastOverview()
	writeJSONResp(w, http.StatusOK, rec)
}

func (s *CockpitServer) handleEvents(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	flusher, ok := w.(http.Flusher)
	if !ok {
		writeJSONResp(w, http.StatusInternalServerError, apiError{Error: "streaming unsupported"})
		return
	}
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache")
	w.Header().Set("Connection", "keep-alive")
	ch := s.hub.subscribe()
	defer s.hub.unsubscribe(ch)
	if initData, err := json.Marshal(s.buildOverview()); err == nil {
		_, _ = fmt.Fprintf(w, "event: overview\ndata: %s\n\n", initData)
		flusher.Flush()
	}
	for {
		select {
		case msg := <-ch:
			if _, err := fmt.Fprintf(w, "event: %s\ndata: %s\n\n", msg.Event, msg.Data); err != nil {
				return
			}
			flusher.Flush()
		case <-r.Context().Done():
			return
		case <-s.shutdownCh:
			return
		}
	}
}

func (s *CockpitServer) handleIndex(w http.ResponseWriter, r *http.Request) {
	if (r.Method != http.MethodGet && r.Method != http.MethodHead) || r.URL.Path != "/" {
		http.NotFound(w, r)
		return
	}
	raw, err := cockpitFS.ReadFile("cockpit/index.html")
	if err != nil {
		http.Error(w, "cockpit unavailable", http.StatusInternalServerError)
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-cache")
	if r.Method == http.MethodHead {
		w.WriteHeader(http.StatusOK)
		return
	}
	_, _ = w.Write(raw)
}

func (s *CockpitServer) handleAssets(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		writeJSONResp(w, http.StatusMethodNotAllowed, apiError{Error: "method not allowed"})
		return
	}
	name := strings.TrimPrefix(path.Clean("/"+strings.TrimPrefix(r.URL.Path, "/assets/")), "/")
	if name == "" || strings.Contains(name, "/") {
		http.NotFound(w, r)
		return
	}
	raw, err := cockpitFS.ReadFile("cockpit/" + name)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	switch path.Ext(name) {
	case ".css":
		w.Header().Set("Content-Type", "text/css; charset=utf-8")
	case ".js":
		w.Header().Set("Content-Type", "application/javascript; charset=utf-8")
	default:
		w.Header().Set("Content-Type", "application/octet-stream")
	}
	w.Header().Set("Cache-Control", "no-cache")
	if r.Method == http.MethodHead {
		w.WriteHeader(http.StatusOK)
		return
	}
	_, _ = w.Write(raw)
}

func (s *CockpitServer) evaluateAdmissionGate(req AdmitRequest) kguard.GateVerdict {
	s.cp.mu.Lock()
	gate := s.cp.gate
	s.cp.mu.Unlock()
	if gate == nil {
		return kguard.AllowVerdict()
	}
	admitGate := *gate
	admitGate.Envelope.RequireSignedReceipt = false
	return admitGate.Evaluate(kguard.PolicyEvaluationRequest{
		Repo: req.Repo, PublicEgress: req.PublicEgress, ModifiedPaths: req.WriteDomains,
		InlineText: req.InlineText, Argv: req.Argv, NowUTC: time.Now().UTC().Format(time.RFC3339),
	})
}

func decodeStrictJSON(body io.Reader, dst any) error {
	raw, err := io.ReadAll(io.LimitReader(body, maxRequestBodyBytes+1))
	if err != nil {
		return errors.New("read request body failed")
	}
	if len(raw) > maxRequestBodyBytes {
		return errors.New("request body exceeds size limit")
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return fmt.Errorf("invalid json: %w", err)
	}
	return nil
}

func classifyControlPlaneError(err error) (int, string) {
	msg := err.Error()
	switch {
	case strings.Contains(msg, kguard.DenyWriteDomainOverlap):
		return http.StatusConflict, kguard.DenyWriteDomainOverlap
	case errors.Is(err, ErrTaskAlreadyExists):
		return http.StatusConflict, "DENY_TASK_ALREADY_EXISTS"
	case errors.Is(err, ErrTaskNotFound):
		return http.StatusNotFound, "DENY_TASK_NOT_FOUND"
	case errors.Is(err, ErrInvalidTransition):
		return http.StatusConflict, "DENY_INVALID_TRANSITION"
	case errors.Is(err, ErrUnauthorizedOwner):
		return http.StatusForbidden, "DENY_UNAUTHORIZED_OWNER"
	case errors.Is(err, ErrApprovalDenied):
		return http.StatusForbidden, extractDenyCode(msg)
	case errors.Is(err, ErrInvalidEvent):
		return http.StatusBadRequest, kguard.DenyMalformedInput
	default:
		return http.StatusInternalServerError, "DENY_INTERNAL_ERROR"
	}
}

func extractDenyCode(msg string) string {
	for _, field := range strings.FieldsFunc(msg, func(r rune) bool { return r == ' ' || r == ':' || r == ',' }) {
		if strings.HasPrefix(field, "DENY_") {
			return field
		}
	}
	return kguard.DenyMissingReceipt
}

func writeJSONResp(w http.ResponseWriter, status int, payload any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(payload)
}
