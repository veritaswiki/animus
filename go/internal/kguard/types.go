package kguard

import (
	"path"
	"strings"
)

const (
	KGuardReceiptDomain = "animus-kguard-receipt-v2\n"

	DenyInvalidReceiptSignature      = "DENY_INVALID_RECEIPT_SIGNATURE"
	DenyReceiptDigestMismatch        = "DENY_RECEIPT_DIGEST_MISMATCH"
	DenyReceiptFailedPresets         = "DENY_RECEIPT_FAILED_PRESETS"
	DenyReceiptNoPassedPresets       = "DENY_RECEIPT_NO_PASSED_PRESETS"
	DenyReceiptMissingFields         = "DENY_RECEIPT_MISSING_FIELDS"
	DenyReceiptUnsupportedAlgorithm  = "DENY_RECEIPT_UNSUPPORTED_ALGORITHM"
	DenyReceiptTaskMismatch          = "DENY_RECEIPT_TASK_MISMATCH"
	DenyInlineBypassToken            = "DENY_INLINE_BYPASS_TOKEN"
	DenyPublicEgressUnrecognizedRepo = "DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO"
	DenyUnauthorizedBuildFileDiff    = "DENY_UNAUTHORIZED_BUILD_FILE_DIFF"
	DenyMissingReceipt               = "DENY_MISSING_RECEIPT"
	DenyEnvelopeExpired              = "DENY_ENVELOPE_EXPIRED"
	DenyMalformedInput               = "DENY_MALFORMED_INPUT"
	DenySensitiveSecretFile          = "DENY_SENSITIVE_SECRET_FILE"
	DenyPublicEgressLeak             = "DENY_PUBLIC_EGRESS_LEAK"
	DenyForbiddenArgv                = "DENY_FORBIDDEN_ARGV"
	DenyWebhookReplay                = "DENY_WEBHOOK_REPLAY"
	DenyWebhookInvalidSignature      = "DENY_WEBHOOK_INVALID_SIGNATURE"
	DenyWebhookTimestampSkew         = "DENY_WEBHOOK_TIMESTAMP_SKEW"
	DenyForbiddenScheduleField       = "DENY_FORBIDDEN_SCHEDULE_FIELD"
	DenyProseComment                 = "DENY_PROSE_COMMENT"
	DenyWriteDomainOverlap           = "DENY_WRITE_DOMAIN_OVERLAP"
)

type RepoVisibility string

const (
	RepoVisibilityLocalOnly RepoVisibility = "local_only"
	RepoVisibilityPrivate   RepoVisibility = "private"
	RepoVisibilityPublic    RepoVisibility = "public"
)

type ReceiptAlgorithm string

const (
	ReceiptAlgorithmHMACSHA256 ReceiptAlgorithm = "hmac-sha256"
	ReceiptAlgorithmEd25519    ReceiptAlgorithm = "ed25519"
)

type VerdictKind string

const (
	VerdictAllow           VerdictKind = "allow"
	VerdictDeny            VerdictKind = "deny"
	VerdictRequireApproval VerdictKind = "require_approval"
	VerdictHalt            VerdictKind = "halt"
)

var DefaultLockedBuildFiles = []string{
	"Cargo.toml",
	"Cargo.lock",
	"build.rs",
	"package.json",
	"package-lock.json",
	"pnpm-lock.yaml",
	"go.mod",
	"go.sum",
	"Makefile",
	".github/",
	".githooks/",
	".cargo/",
	"deploy/",
	"scripts/",
}

var DefaultInlineBypassMarkers = []string{
	"kguard:bypass",
	"kguard-bypass",
	"kguard_bypass",
	"animus:bypass",
	"skip-kguard",
	"bypass-gate",
	"no-verify-receipt",
	"force-allow-gate",
}

type GateVerdict struct {
	Verdict VerdictKind `json:"verdict"`
	Code    string      `json:"code,omitempty"`
	Reason  string      `json:"reason,omitempty"`
}

func AllowVerdict() GateVerdict {
	return GateVerdict{Verdict: VerdictAllow}
}

func DenyVerdict(code, reason string) GateVerdict {
	return GateVerdict{
		Verdict: VerdictDeny,
		Code:    code,
		Reason:  reason,
	}
}

func RequireApprovalVerdict(code, reason string) GateVerdict {
	return GateVerdict{
		Verdict: VerdictRequireApproval,
		Code:    code,
		Reason:  reason,
	}
}

func HaltVerdict(code, reason string) GateVerdict {
	return GateVerdict{
		Verdict: VerdictHalt,
		Code:    code,
		Reason:  reason,
	}
}

func (v GateVerdict) IsAllow() bool {
	return v.Verdict == VerdictAllow
}

type BuildFileLockPolicy struct {
	LockedPatterns     []string `json:"lockedPatterns"`
	AllowUnlockedPaths []string `json:"allowUnlockedPaths"`
	EnforceFailClosed  bool     `json:"enforceFailClosed"`
}

func DefaultBuildFileLockPolicy() BuildFileLockPolicy {
	patterns := make([]string, len(DefaultLockedBuildFiles))
	copy(patterns, DefaultLockedBuildFiles)
	return BuildFileLockPolicy{
		LockedPatterns:     patterns,
		AllowUnlockedPaths: []string{},
		EnforceFailClosed:  true,
	}
}

func (p BuildFileLockPolicy) IsPathLocked(rawPath string) bool {
	if !p.EnforceFailClosed {
		return false
	}
	norm, traversal := normalizeRepoPath(rawPath)
	if traversal {
		return true
	}
	if norm == "" {
		return false
	}
	for _, allowed := range p.AllowUnlockedPaths {
		allowedNorm, allowedTraversal := normalizeRepoPath(allowed)
		if !allowedTraversal && allowedNorm == norm {
			return false
		}
	}
	patterns := p.LockedPatterns
	if len(patterns) == 0 {
		patterns = DefaultLockedBuildFiles
	}
	for _, pat := range patterns {
		if pathMatchesLockPattern(norm, pat) {
			return true
		}
	}
	return false
}

func normalizeRepoPath(raw string) (string, bool) {
	s := strings.TrimSpace(strings.ReplaceAll(raw, "\\", "/"))
	if s == "" {
		return "", false
	}
	for strings.HasPrefix(s, "./") {
		s = strings.TrimPrefix(s, "./")
	}
	for strings.HasPrefix(s, "/") {
		s = strings.TrimPrefix(s, "/")
	}
	if s == "" {
		return "", false
	}
	cleaned := path.Clean(s)
	if cleaned == "." {
		return "", false
	}
	if cleaned == ".." || strings.HasPrefix(cleaned, "../") {
		return cleaned, true
	}
	return cleaned, false
}

func pathMatchesLockPattern(normalizedPath, rawPattern string) bool {
	pat := strings.TrimSpace(strings.ReplaceAll(rawPattern, "\\", "/"))
	for strings.HasPrefix(pat, "./") {
		pat = strings.TrimPrefix(pat, "./")
	}
	for strings.HasPrefix(pat, "/") {
		pat = strings.TrimPrefix(pat, "/")
	}
	if pat == "" {
		return false
	}
	if strings.HasSuffix(pat, "/") {
		dir := strings.TrimSuffix(pat, "/")
		return normalizedPath == dir ||
			strings.HasPrefix(normalizedPath, pat) ||
			strings.Contains(normalizedPath, "/"+pat)
	}
	return normalizedPath == pat || strings.HasSuffix(normalizedPath, "/"+pat)
}

type PolicyEnvelopeV2 struct {
	SchemaVersion            uint32                    `json:"schemaVersion"`
	EnvelopeID               string                    `json:"envelopeId,omitempty"`
	TaskID                   string                    `json:"taskId,omitempty"`
	IssuedAtUTC              string                    `json:"issuedAtUtc,omitempty"`
	ExpiresAtUTC             string                    `json:"expiresAtUtc,omitempty"`
	RepoVisibility           map[string]RepoVisibility `json:"repoVisibility"`
	BuildFileLock            BuildFileLockPolicy       `json:"buildFileLock"`
	RequireSignedReceipt     bool                      `json:"requireSignedReceipt"`
	AllowedPublicEgressRepos []string                  `json:"allowedPublicEgressRepos"`
	BlockedBypassMarkers     []string                  `json:"blockedBypassMarkers"`
	MaxStdinBytes            int                       `json:"maxStdinBytes,omitempty"`
}

type GateReceipt struct {
	Algorithm          ReceiptAlgorithm `json:"algorithm"`
	TaskID             string           `json:"taskId"`
	Repo               string           `json:"repo"`
	BaseCommit         string           `json:"baseCommit"`
	PassedPresets      []string         `json:"passedPresets"`
	FailedPresets      []string         `json:"failedPresets"`
	CanonicalDigestHex string           `json:"canonicalDigestHex"`
	Nonce              string           `json:"nonce"`
	SignatureHex       string           `json:"signatureHex"`
	PublicKeyB64URL    string           `json:"publicKeyB64URL,omitempty"`
}

type PolicyEvaluationRequest struct {
	Repo          string       `json:"repo"`
	PublicEgress  bool         `json:"publicEgress"`
	ModifiedPaths []string     `json:"modifiedPaths,omitempty"`
	InlineText    string       `json:"inlineText,omitempty"`
	DiffPayload   string       `json:"diffPayload,omitempty"`
	Argv          []string     `json:"argv,omitempty"`
	Receipt       *GateReceipt `json:"receipt,omitempty"`
	NowUTC        string       `json:"nowUtc,omitempty"`
}
