package policy

import (
	"errors"
	"net"
	"path/filepath"
	"strings"
)

var (
	ErrMissingEvidence = errors.New("missing required sources or verification trace")
)

type Lane string

const (
	LaneGreen  Lane = "green"
	LaneYellow Lane = "yellow"
	LaneRed    Lane = "red"
)

type DecisionAction string

const (
	ActionAllow DecisionAction = "allow"
	ActionBlock DecisionAction = "block"
)

type ActionRequest struct {
	Operation          string
	Path               string
	WorkspaceRoot      string
	Command            string
	TargetHost         string
	SourcesRead        []string
	IsIsolatedWorktree bool
}

type GuardDecision struct {
	Lane             Lane
	Action           DecisionAction
	Allowed          bool
	RequiresApproval bool
	Reason           string
	RewrittenCommand string
}

type EvidenceCheckRequest struct {
	OutputKind        string
	SourcesRead       []string
	VerificationTrace []string
}

type Guard struct {
	trustedHosts map[string]struct{}
}

func NewGuard(trustedHosts []string) *Guard {
	hosts := make(map[string]struct{}, len(trustedHosts))
	for _, h := range trustedHosts {
		norm := normalizeHost(h)
		if norm != "" {
			hosts[norm] = struct{}{}
		}
	}
	return &Guard{trustedHosts: hosts}
}

func (g *Guard) Evaluate(req ActionRequest) GuardDecision {
	op := strings.ToLower(strings.TrimSpace(req.Operation))

	if isSecretPath(req.Path) || commandTouchesSecret(req.Command) {
		return blockRed("secret_or_credential_path_blocked")
	}

	if req.Path != "" {
		if !isPathWithinWorkspace(req.Path, req.WorkspaceRoot) {
			return blockRed("path_outside_workspace_blocked")
		}
	}

	if strings.TrimSpace(req.TargetHost) != "" {
		if !g.isTrustedHost(req.TargetHost) {
			return blockRed("untrusted_egress_host_blocked")
		}
	}

	if op == "git_push" || isGitPushCommand(req.Command) {
		return blockRed("git_push_requires_approval")
	}

	if op == "service_control" || isSystemctlMutateCommand(req.Command) {
		return blockRed("service_mutation_requires_approval")
	}

	var rewrittenCmd string
	if strings.TrimSpace(req.Command) != "" {
		res, err := RewriteCommand(req.Command, req.WorkspaceRoot)
		if err != nil {
			return blockRed("unsafe_command_blocked")
		}
		if res.Changed {
			rewrittenCmd = res.Rewritten
		}
	}

	switch op {
	case "read", "search", "test":
		return GuardDecision{
			Lane:             LaneGreen,
			Action:           ActionAllow,
			Allowed:          true,
			RequiresApproval: false,
			Reason:           "workspace_scoped_green_action",
			RewrittenCommand: rewrittenCmd,
		}
	case "edit", "write", "cache_cleanup":
		if !req.IsIsolatedWorktree {
			return blockRed("mutation_outside_isolated_worktree")
		}
		return GuardDecision{
			Lane:             LaneYellow,
			Action:           ActionAllow,
			Allowed:          true,
			RequiresApproval: false,
			Reason:           "isolated_worktree_yellow_action",
			RewrittenCommand: rewrittenCmd,
		}
	case "delete":
		if !req.IsIsolatedWorktree || req.Path == "" {
			return blockRed("delete_requires_approval")
		}
		return GuardDecision{
			Lane:             LaneYellow,
			Action:           ActionAllow,
			Allowed:          true,
			RequiresApproval: false,
			Reason:           "isolated_worktree_delete_allowed",
			RewrittenCommand: rewrittenCmd,
		}
	case "exec":
		if rewrittenCmd != "" && req.IsIsolatedWorktree {
			return GuardDecision{
				Lane:             LaneYellow,
				Action:           ActionAllow,
				Allowed:          true,
				RequiresApproval: false,
				Reason:           "rewritten_workspace_command_allowed",
				RewrittenCommand: rewrittenCmd,
			}
		}
		return blockRed("unclassified_exec_requires_approval")
	case "egress":
		if strings.TrimSpace(req.TargetHost) != "" && g.isTrustedHost(req.TargetHost) {
			return GuardDecision{
				Lane:             LaneGreen,
				Action:           ActionAllow,
				Allowed:          true,
				RequiresApproval: false,
				Reason:           "trusted_egress_allowed",
			}
		}
		return blockRed("untrusted_egress_host_blocked")
	default:
		return blockRed("unknown_operation_fail_closed")
	}
}

func (g *Guard) VerifyEvidence(req EvidenceCheckRequest) error {
	if !hasNonEmptyEntry(req.SourcesRead) {
		return ErrMissingEvidence
	}
	if !hasNonEmptyEntry(req.VerificationTrace) {
		return ErrMissingEvidence
	}
	return nil
}

func (g *Guard) isTrustedHost(raw string) bool {
	norm := normalizeHost(raw)
	if norm == "" {
		return false
	}
	_, ok := g.trustedHosts[norm]
	return ok
}

func blockRed(reason string) GuardDecision {
	return GuardDecision{
		Lane:             LaneRed,
		Action:           ActionBlock,
		Allowed:          false,
		RequiresApproval: true,
		Reason:           reason,
	}
}

func normalizeHost(raw string) string {
	s := strings.TrimSpace(strings.ToLower(raw))
	if s == "" {
		return ""
	}
	if idx := strings.Index(s, "://"); idx >= 0 {
		s = s[idx+3:]
	}
	if idx := strings.IndexByte(s, '/'); idx >= 0 {
		s = s[:idx]
	}
	if host, _, err := net.SplitHostPort(s); err == nil {
		s = host
	}
	return strings.Trim(s, "[]")
}

func isPathWithinWorkspace(targetPath, workspaceRoot string) bool {
	rawTarget := strings.TrimSpace(targetPath)
	rawRoot := strings.TrimSpace(workspaceRoot)
	if rawTarget == "" || rawRoot == "" {
		return false
	}
	if strings.HasPrefix(rawTarget, "~") {
		return false
	}

	cleanRoot := filepath.Clean(rawRoot)
	var candidate string
	if filepath.IsAbs(rawTarget) {
		candidate = filepath.Clean(rawTarget)
	} else {
		candidate = filepath.Clean(filepath.Join(cleanRoot, rawTarget))
	}

	rel, err := filepath.Rel(cleanRoot, candidate)
	if err != nil {
		return false
	}
	if rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) || filepath.IsAbs(rel) {
		return false
	}
	return true
}

func isSecretPath(path string) bool {
	raw := strings.TrimSpace(path)
	if raw == "" {
		return false
	}
	normalized := strings.ToLower(filepath.ToSlash(raw))
	if normalized == "/etc/shadow" || strings.HasSuffix(normalized, "/etc/shadow") {
		return true
	}

	segments := strings.Split(normalized, "/")
	for _, seg := range segments {
		if seg == ".ssh" || seg == ".env" || strings.HasPrefix(seg, ".env.") {
			return true
		}
		if seg == "id_rsa" || seg == "id_ed25519" || seg == "credentials.json" || seg == ".netrc" {
			return true
		}
	}

	base := filepath.Base(normalized)
	if strings.HasSuffix(base, ".pem") || strings.HasSuffix(base, ".key") {
		return true
	}
	return false
}

func commandTouchesSecret(cmd string) bool {
	if strings.TrimSpace(cmd) == "" {
		return false
	}
	for _, tok := range strings.Fields(cmd) {
		cleaned := cleanRawToken(tok)
		if isSecretPath(cleaned) {
			return true
		}
	}
	return false
}

func isGitPushCommand(cmd string) bool {
	tokens := strings.Fields(strings.ToLower(cmd))
	for i := 0; i < len(tokens); i++ {
		if tokens[i] != "git" {
			continue
		}
		for j := i + 1; j < len(tokens); j++ {
			tok := tokens[j]
			if tok == "&&" || tok == ";" || tok == "|" || tok == "||" {
				break
			}
			if strings.HasPrefix(tok, "-") {
				continue
			}
			if tok == "push" {
				return true
			}
			break
		}
	}
	return false
}

func isSystemctlMutateCommand(cmd string) bool {
	tokens := strings.Fields(strings.ToLower(cmd))
	for i := 0; i < len(tokens); i++ {
		if tokens[i] != "systemctl" {
			continue
		}
		for j := i + 1; j < len(tokens); j++ {
			tok := tokens[j]
			if tok == "&&" || tok == ";" || tok == "|" || tok == "||" {
				break
			}
			if strings.HasPrefix(tok, "-") {
				continue
			}
			if tok == "stop" || tok == "restart" || tok == "disable" || tok == "mask" {
				return true
			}
			break
		}
	}
	return false
}

func hasNonEmptyEntry(items []string) bool {
	for _, item := range items {
		if strings.TrimSpace(item) != "" {
			return true
		}
	}
	return false
}
