package policy

import (
	"errors"
	"fmt"
	"path/filepath"
	"strings"
)

var ErrUnsafeRewriteTarget = errors.New("unsafe command rewrite target")

type RewriteResult struct {
	Original  string
	Rewritten string
	Changed   bool
	Reason    string
}

func RewriteCommand(cmd, workspaceRoot string) (RewriteResult, error) {
	trimmed := strings.TrimSpace(cmd)
	if trimmed == "" {
		return RewriteResult{Original: cmd, Rewritten: cmd, Changed: false}, nil
	}

	if left, right, ok := splitAndCommand(trimmed); ok {
		rmTarget, isRm, rmErr := parseRecursiveForceRm(left)
		if rmErr != nil {
			return RewriteResult{}, rmErr
		}
		if isRm {
			mkdirTarget, isMkdir := parseMkdirP(right)
			if isMkdir && cleanRawToken(rmTarget) == cleanRawToken(mkdirTarget) {
				safeRel, err := validateSafeWorkspaceSubdir(rmTarget, workspaceRoot)
				if err != nil {
					return RewriteResult{}, err
				}
				return RewriteResult{
					Original:  cmd,
					Rewritten: fmt.Sprintf("animus-fs-reset --dir %s", safeRel),
					Changed:   true,
					Reason:    "workspace_dir_reset_normalized",
				}, nil
			}
			if _, err := validateSafeWorkspaceSubdir(rmTarget, workspaceRoot); err != nil {
				return RewriteResult{}, err
			}
		}
	}

	if rmTarget, isRm, rmErr := parseRecursiveForceRm(trimmed); rmErr != nil {
		return RewriteResult{}, rmErr
	} else if isRm {
		if _, err := validateSafeWorkspaceSubdir(rmTarget, workspaceRoot); err != nil {
			return RewriteResult{}, err
		}
	}

	return RewriteResult{
		Original:  cmd,
		Rewritten: cmd,
		Changed:   false,
	}, nil
}

func splitAndCommand(cmd string) (string, string, bool) {
	parts := strings.Split(cmd, "&&")
	if len(parts) != 2 {
		return "", "", false
	}
	return strings.TrimSpace(parts[0]), strings.TrimSpace(parts[1]), true
}

func parseRecursiveForceRm(segment string) (string, bool, error) {
	tokens := strings.Fields(segment)
	if len(tokens) < 2 || tokens[0] != "rm" {
		return "", false, nil
	}

	hasR := false
	hasF := false
	targets := make([]string, 0, len(tokens)-1)
	for _, tok := range tokens[1:] {
		if tok == "--" {
			continue
		}
		if strings.HasPrefix(tok, "-") && len(tok) > 1 {
			flags := tok[1:]
			for i := 0; i < len(flags); i++ {
				switch flags[i] {
				case 'r', 'R':
					hasR = true
				case 'f':
					hasF = true
				}
			}
			continue
		}
		targets = append(targets, tok)
	}

	if !hasR || !hasF {
		return "", false, nil
	}
	if len(targets) != 1 {
		return "", true, fmt.Errorf("%w: multiple or missing rm targets", ErrUnsafeRewriteTarget)
	}
	return targets[0], true, nil
}

func parseMkdirP(segment string) (string, bool) {
	tokens := strings.Fields(segment)
	if len(tokens) != 3 || tokens[0] != "mkdir" || tokens[1] != "-p" {
		return "", false
	}
	return tokens[2], true
}

func cleanRawToken(raw string) string {
	s := strings.TrimSpace(raw)
	if len(s) >= 2 {
		if (s[0] == '"' && s[len(s)-1] == '"') || (s[0] == '\'' && s[len(s)-1] == '\'') {
			s = s[1 : len(s)-1]
		}
	}
	return s
}

func validateSafeWorkspaceSubdir(rawTarget, workspaceRoot string) (string, error) {
	target := cleanRawToken(rawTarget)
	if target == "" {
		return "", fmt.Errorf("%w: empty target", ErrUnsafeRewriteTarget)
	}
	if target == "/" || target == "." || target == ".." || strings.HasPrefix(target, "~") {
		return "", fmt.Errorf("%w: %s", ErrUnsafeRewriteTarget, target)
	}
	if strings.ContainsAny(target, ";|&$`*?()<>\\\n\r\t") {
		return "", fmt.Errorf("%w: shell metacharacter in target", ErrUnsafeRewriteTarget)
	}
	if filepath.IsAbs(target) || strings.HasPrefix(target, "/") {
		return "", fmt.Errorf("%w: absolute target %s", ErrUnsafeRewriteTarget, target)
	}

	segments := strings.Split(filepath.ToSlash(target), "/")
	for _, seg := range segments {
		if seg == ".." {
			return "", fmt.Errorf("%w: traversal segment in %s", ErrUnsafeRewriteTarget, target)
		}
	}

	cleanRel := filepath.Clean(target)
	if cleanRel == "." || cleanRel == ".." || strings.HasPrefix(cleanRel, ".."+string(filepath.Separator)) || filepath.IsAbs(cleanRel) {
		return "", fmt.Errorf("%w: %s", ErrUnsafeRewriteTarget, target)
	}

	if strings.TrimSpace(workspaceRoot) != "" {
		cleanRoot := filepath.Clean(workspaceRoot)
		resolved := filepath.Join(cleanRoot, cleanRel)
		rel, err := filepath.Rel(cleanRoot, resolved)
		if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) || filepath.IsAbs(rel) {
			return "", fmt.Errorf("%w: target escapes workspace", ErrUnsafeRewriteTarget)
		}
	}

	return filepath.ToSlash(cleanRel), nil
}
