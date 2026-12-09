package kguard

import (
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

const (
	PrivateOverlayEnvVar   = "ANIMUS_KGUARD_PRIVATE_OVERLAY"
	defaultWebhookSkewSecs = int64(300)
)

var forbiddenShellBinaries = map[string]struct{}{
	"sh":         {},
	"bash":       {},
	"zsh":        {},
	"dash":       {},
	"fish":       {},
	"ksh":        {},
	"csh":        {},
	"tcsh":       {},
	"cmd":        {},
	"cmd.exe":    {},
	"powershell": {},
	"pwsh":       {},
}

func ContainsInlineBypassToken(text string, extraMarkers []string) (string, bool) {
	lower := strings.ToLower(text)
	for _, marker := range DefaultInlineBypassMarkers {
		if strings.Contains(lower, marker) {
			return marker, true
		}
	}
	for _, marker := range extraMarkers {
		m := strings.ToLower(strings.TrimSpace(marker))
		if m != "" && strings.Contains(lower, m) {
			return m, true
		}
	}
	return "", false
}

type PrivateOverlayConfig struct {
	ForbiddenTokens   []string `json:"forbiddenTokens"`
	ForbiddenPatterns []string `json:"forbiddenPatterns"`
	compiled          []*regexp.Regexp
}

func LoadPrivateOverlay(path string) (PrivateOverlayConfig, error) {
	trimmed := strings.TrimSpace(path)
	if trimmed == "" {
		return PrivateOverlayConfig{}, nil
	}
	info, err := os.Lstat(trimmed)
	if err != nil {
		return PrivateOverlayConfig{}, err
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return PrivateOverlayConfig{}, errors.New(DenySensitiveSecretFile + ": private overlay symlink rejected")
	}
	if !info.Mode().IsRegular() {
		return PrivateOverlayConfig{}, errors.New(DenySensitiveSecretFile + ": private overlay must be a regular file")
	}
	if info.Mode().Perm()&0o077 != 0 {
		return PrivateOverlayConfig{}, errors.New(DenySensitiveSecretFile + ": private overlay must have 0600 permissions")
	}
	raw, err := os.ReadFile(trimmed)
	if err != nil {
		return PrivateOverlayConfig{}, err
	}
	var cfg PrivateOverlayConfig
	if err := json.Unmarshal(raw, &cfg); err != nil {
		return PrivateOverlayConfig{}, fmt.Errorf("%s: invalid private overlay json: %w", DenyMalformedInput, err)
	}
	for _, pat := range cfg.ForbiddenPatterns {
		p := strings.TrimSpace(pat)
		if p == "" {
			continue
		}
		re, err := regexp.Compile(p)
		if err != nil {
			return PrivateOverlayConfig{}, fmt.Errorf("%s: invalid overlay regex: %w", DenyMalformedInput, err)
		}
		cfg.compiled = append(cfg.compiled, re)
	}
	return cfg, nil
}

func ParseStrictArgv(argv []string) ([]string, error) {
	if len(argv) == 0 {
		return nil, errors.New(DenyForbiddenArgv + ": empty argv")
	}
	exe := strings.TrimSpace(argv[0])
	if exe == "" {
		return nil, errors.New(DenyForbiddenArgv + ": empty executable name")
	}
	if strings.ContainsAny(exe, " \t\r\n\x00\"';|&`$<>()") {
		return nil, errors.New(DenyForbiddenArgv + ": shell metacharacter or quoting in executable")
	}
	base := strings.ToLower(filepath.Base(strings.ReplaceAll(exe, "\\", "/")))
	if _, banned := forbiddenShellBinaries[base]; banned {
		return nil, fmt.Errorf("%s: shell interpreter %q is forbidden", DenyForbiddenArgv, base)
	}
	cleaned := make([]string, 0, len(argv))
	cleaned = append(cleaned, exe)
	for _, arg := range argv[1:] {
		if strings.ContainsAny(arg, "\x00\n\r;|&`") || strings.Contains(arg, "$(") {
			return nil, fmt.Errorf("%s: forbidden shell control token in arg %q", DenyForbiddenArgv, arg)
		}
		if hasUnbalancedQuotes(arg) || hasEmbeddedQuoteSpoof(arg) {
			return nil, fmt.Errorf("%s: quoting spoofing detected in arg %q", DenyForbiddenArgv, arg)
		}
		cleaned = append(cleaned, arg)
	}
	return cleaned, nil
}

func hasUnbalancedQuotes(s string) bool {
	if strings.Count(s, "\"")%2 != 0 {
		return true
	}
	if strings.Count(s, "'")%2 != 0 {
		return true
	}
	return false
}

func hasEmbeddedQuoteSpoof(s string) bool {
	trimmed := strings.TrimSpace(s)
	if len(trimmed) >= 2 {
		if (trimmed[0] == '"' && trimmed[len(trimmed)-1] == '"') ||
			(trimmed[0] == '\'' && trimmed[len(trimmed)-1] == '\'') {
			return true
		}
	}
	return strings.Contains(s, "\\\"") || strings.Contains(s, "\\'")
}

type WebhookReplayGuard struct {
	secret      []byte
	maxSkewSecs int64
	cache       *crypto.BoundedReplayCache
}

func NewWebhookReplayGuard(secret []byte, maxSkewSecs int64, cacheLimit int) *WebhookReplayGuard {
	keyCopy := make([]byte, len(secret))
	copy(keyCopy, secret)
	if maxSkewSecs <= 0 {
		maxSkewSecs = defaultWebhookSkewSecs
	}
	return &WebhookReplayGuard{
		secret:      keyCopy,
		maxSkewSecs: maxSkewSecs,
		cache:       crypto.NewBoundedReplayCache(cacheLimit),
	}
}

func (g *WebhookReplayGuard) Sign(timestampUnix int64, nonce string, body []byte) string {
	msg := webhookSigningInput(timestampUnix, nonce, body)
	return HMACSHA256Hex(g.secret, msg)
}

func (g *WebhookReplayGuard) Verify(timestampUnix int64, nonce string, body []byte, signatureHex string, nowUnix int64) GateVerdict {
	if len(g.secret) == 0 || strings.TrimSpace(nonce) == "" || strings.TrimSpace(signatureHex) == "" || timestampUnix <= 0 {
		return DenyVerdict(DenyMalformedInput, "webhook verification missing required fields")
	}
	delta := nowUnix - timestampUnix
	if delta < 0 {
		delta = -delta
	}
	if delta > g.maxSkewSecs {
		return DenyVerdict(DenyWebhookTimestampSkew, "webhook timestamp outside allowed skew window")
	}
	expected := g.Sign(timestampUnix, nonce, body)
	if subtle.ConstantTimeCompare([]byte(expected), []byte(strings.TrimSpace(signatureHex))) != 1 {
		return DenyVerdict(DenyWebhookInvalidSignature, "webhook HMAC-SHA256 signature mismatch")
	}
	exp := timestampUnix + g.maxSkewSecs + 1
	if err := g.cache.CheckAndRecord(strings.TrimSpace(nonce), exp, nowUnix); err != nil {
		return DenyVerdict(DenyWebhookReplay, "webhook replay nonce detected")
	}
	return AllowVerdict()
}

func webhookSigningInput(timestampUnix int64, nonce string, body []byte) []byte {
	prefix := strconv.FormatInt(timestampUnix, 10) + "." + strings.TrimSpace(nonce) + "."
	out := make([]byte, 0, len(prefix)+len(body))
	out = append(out, prefix...)
	out = append(out, body...)
	return out
}

type AxiomReachabilityGate struct {
	Envelope  PolicyEnvelopeV2
	Authority *ReceiptAuthority
	Overlay   PrivateOverlayConfig
	Webhook   *WebhookReplayGuard
}

func NewAxiomReachabilityGate(env PolicyEnvelopeV2, auth *ReceiptAuthority, overlayPath string) (*AxiomReachabilityGate, error) {
	resolvedOverlay := strings.TrimSpace(overlayPath)
	if resolvedOverlay == "" {
		resolvedOverlay = strings.TrimSpace(os.Getenv(PrivateOverlayEnvVar))
	}
	overlay, err := LoadPrivateOverlay(resolvedOverlay)
	if err != nil {
		return nil, err
	}
	return &AxiomReachabilityGate{
		Envelope:  env,
		Authority: auth,
		Overlay:   overlay,
	}, nil
}

func (g *AxiomReachabilityGate) ScanPublicEgress(payload string) []string {
	if strings.TrimSpace(payload) == "" {
		return nil
	}
	hits := make(map[string]struct{})
	for _, rule := range crypto.DetectSensitivePatterns(payload) {
		hits[rule] = struct{}{}
	}
	lowerPayload := strings.ToLower(payload)
	for _, tok := range g.Overlay.ForbiddenTokens {
		t := strings.TrimSpace(tok)
		if t != "" && strings.Contains(lowerPayload, strings.ToLower(t)) {
			hits["private-overlay-token"] = struct{}{}
		}
	}
	for _, re := range g.Overlay.compiled {
		if re.MatchString(payload) {
			hits["private-overlay-pattern"] = struct{}{}
		}
	}
	if len(hits) == 0 {
		return nil
	}
	out := make([]string, 0, len(hits))
	for k := range hits {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

func (g *AxiomReachabilityGate) Evaluate(req PolicyEvaluationRequest) GateVerdict {
	if strings.TrimSpace(g.Envelope.ExpiresAtUTC) != "" {
		expiresAt, err := time.Parse(time.RFC3339, strings.TrimSpace(g.Envelope.ExpiresAtUTC))
		if err != nil {
			return DenyVerdict(DenyEnvelopeExpired, "policy envelope expiresAtUtc is malformed")
		}
		if strings.TrimSpace(req.NowUTC) != "" {
			now, err := time.Parse(time.RFC3339, strings.TrimSpace(req.NowUTC))
			if err != nil {
				return DenyVerdict(DenyEnvelopeExpired, "evaluation nowUtc timestamp is malformed")
			}
			if !now.Before(expiresAt) {
				return DenyVerdict(DenyEnvelopeExpired, "policy envelope has expired")
			}
		}
	}

	if req.InlineText != "" {
		if marker, found := ContainsInlineBypassToken(req.InlineText, g.Envelope.BlockedBypassMarkers); found {
			return DenyVerdict(DenyInlineBypassToken, fmt.Sprintf("inline unsigned bypass marker '%s' is forbidden", marker))
		}
	}
	if req.DiffPayload != "" {
		if marker, found := ContainsInlineBypassToken(req.DiffPayload, g.Envelope.BlockedBypassMarkers); found {
			return DenyVerdict(DenyInlineBypassToken, fmt.Sprintf("inline unsigned bypass marker '%s' is forbidden", marker))
		}
	}

	if req.PublicEgress {
		vis := g.Envelope.ResolveRepoVisibility(req.Repo)
		allowed := len(g.Envelope.AllowedPublicEgressRepos) == 0
		if !allowed {
			for _, r := range g.Envelope.AllowedPublicEgressRepos {
				if strings.TrimSpace(r) == strings.TrimSpace(req.Repo) {
					allowed = true
					break
				}
			}
		}
		if vis != RepoVisibilityPublic || !allowed {
			return DenyVerdict(
				DenyPublicEgressUnrecognizedRepo,
				fmt.Sprintf("public egress denied for repo '%s' (visibility: %s)", req.Repo, vis),
			)
		}
		if leaks := g.ScanPublicEgress(req.DiffPayload + "\n" + req.InlineText); len(leaks) > 0 {
			return DenyVerdict(
				DenyPublicEgressLeak,
				"public egress blocked due to sensitive patterns: "+strings.Join(leaks, ", "),
			)
		}
	}

	for _, p := range req.ModifiedPaths {
		if g.Envelope.BuildFileLock.IsPathLocked(p) {
			return DenyVerdict(
				DenyUnauthorizedBuildFileDiff,
				fmt.Sprintf("unauthorized modification to locked build file '%s'", p),
			)
		}
	}

	if len(req.Argv) > 0 {
		if _, err := ParseStrictArgv(req.Argv); err != nil {
			return DenyVerdict(DenyForbiddenArgv, err.Error())
		}
	}

	if g.Envelope.RequireSignedReceipt {
		if req.Receipt == nil {
			return DenyVerdict(DenyMissingReceipt, "signed gate receipt is required")
		}
		if strings.TrimSpace(g.Envelope.TaskID) != "" &&
			strings.TrimSpace(req.Receipt.TaskID) != strings.TrimSpace(g.Envelope.TaskID) {
			return DenyVerdict(
				DenyReceiptTaskMismatch,
				fmt.Sprintf("receipt task_id '%s' != envelope task_id '%s'", req.Receipt.TaskID, g.Envelope.TaskID),
			)
		}
		verdict := g.Authority.Verify(*req.Receipt)
		if !verdict.IsAllow() {
			return verdict
		}
	}

	return AllowVerdict()
}
