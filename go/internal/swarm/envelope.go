package swarm

import (
	"fmt"
	"regexp"
	"strings"
)

type ValidationError struct {
	Code       int
	Violations []string
}

func (e *ValidationError) Error() string {
	return fmt.Sprintf("HTTP %d: %s", e.Code, strings.Join(e.Violations, "; "))
}

type MacroGoalEnvelope struct {
	ID                   string
	What                 string
	Why                  string
	AxiomPack            []AxiomItem
	Guardrails           []string
	DisjointWriteDomains []string
	ExecutableDoD        []string
	BackendSupportsSwarm bool
	EstimatedFiles       int
	PublicRepo           bool
}

var (
	stepScriptPattern    = regexp.MustCompile(`(?i)\bstep\s+[1-9]\d*\s*[:.)-]`)
	numberedStepPattern  = regexp.MustCompile(`(?m)(?:^|\s)[1-9]\d*[.)]\s+\S+`)
	unixHomePathPattern  = regexp.MustCompile(`(?:^|[^A-Za-z0-9_])/(?:home|Users|root)/[A-Za-z0-9._-]+(?:/[^\s"'` + "`" + `]*)?`)
	winHomePathPattern   = regexp.MustCompile(`[A-Za-z]:\\Users\\[A-Za-z0-9._-]+(?:\\[^\s"'` + "`" + `]*)?`)
	tildeHomePathPattern = regexp.MustCompile(`(?:^|[^A-Za-z0-9_])~/[A-Za-z0-9._-]+`)
	privateJargonPattern = regexp.MustCompile(`\b(?:(?:internal|private|local)::[A-Za-z0-9._-]+|(?:INTERNAL|PRIVATE|CODENAME)_[A-Z0-9_]+|T-\d{2,})\b`)
)

func hasNonEmptyEntry(items []string) bool {
	for _, s := range items {
		if strings.TrimSpace(s) != "" {
			return true
		}
	}
	return false
}

func containsMicromanagementScript(guardrails []string) bool {
	joined := strings.Join(guardrails, "\n")
	if len(stepScriptPattern.FindAllString(joined, -1)) >= 2 {
		return true
	}
	for _, g := range guardrails {
		if len(numberedStepPattern.FindAllString(g, -1)) >= 3 {
			return true
		}
	}
	return false
}

func containsUnreachableLocalPath(text string) bool {
	return unixHomePathPattern.MatchString(text) ||
		winHomePathPattern.MatchString(text) ||
		tildeHomePathPattern.MatchString(text)
}

func axiomPackDefinesTerm(pack []AxiomItem, term string) bool {
	lower := strings.ToLower(term)
	for _, item := range pack {
		if strings.Contains(strings.ToLower(item.ID), lower) ||
			strings.Contains(strings.ToLower(item.Title), lower) ||
			strings.Contains(strings.ToLower(item.Rule), lower) {
			return true
		}
	}
	return false
}

func ValidateEnvelope(env MacroGoalEnvelope) *ValidationError {
	var violations []string

	if strings.TrimSpace(env.What) == "" {
		violations = append(violations, "What must not be empty")
	}
	if strings.TrimSpace(env.Why) == "" {
		violations = append(violations, "Why must not be empty")
	}
	if !hasNonEmptyEntry(env.ExecutableDoD) {
		violations = append(violations, "ExecutableDoD must not be empty")
	}

	if containsMicromanagementScript(env.Guardrails) {
		violations = append(violations, "Guardrails must not contain step-by-step micromanagement scripts")
	}

	if env.BackendSupportsSwarm && env.EstimatedFiles > 0 && env.EstimatedFiles <= 2 && len(env.DisjointWriteDomains) == 0 {
		violations = append(violations, "unmotivated micro-splitting rejected on swarm-capable backend")
	}

	corpus := make([]string, 0, 2+len(env.Guardrails)+len(env.ExecutableDoD)+len(env.DisjointWriteDomains))
	corpus = append(corpus, env.What, env.Why)
	corpus = append(corpus, env.Guardrails...)
	corpus = append(corpus, env.ExecutableDoD...)
	corpus = append(corpus, env.DisjointWriteDomains...)

	pathFlagged := false
	seenUndefinedJargon := make(map[string]struct{})
	for _, text := range corpus {
		if !pathFlagged && containsUnreachableLocalPath(text) {
			violations = append(violations, "unreachable local absolute path detected")
			pathFlagged = true
		}
		for _, term := range privateJargonPattern.FindAllString(text, -1) {
			if env.PublicRepo {
				if _, already := seenUndefinedJargon[term]; !already {
					seenUndefinedJargon[term] = struct{}{}
					violations = append(violations, "private jargon forbidden in public repo: "+term)
				}
				continue
			}
			if !axiomPackDefinesTerm(env.AxiomPack, term) {
				if _, already := seenUndefinedJargon[term]; !already {
					seenUndefinedJargon[term] = struct{}{}
					violations = append(violations, "undefined private jargon without axiom pack definition: "+term)
				}
			}
		}
	}

	normalizedDomains := make([]string, 0, len(env.DisjointWriteDomains))
	for _, raw := range env.DisjointWriteDomains {
		norm, err := NormalizePrefix(raw)
		if err != nil {
			violations = append(violations, "invalid write domain "+raw+": "+err.Error())
			continue
		}
		for _, prev := range normalizedDomains {
			if PrefixesOverlap(prev, norm) {
				violations = append(violations, "overlapping DisjointWriteDomains: "+prev+" and "+norm)
			}
		}
		normalizedDomains = append(normalizedDomains, norm)
	}

	if len(violations) > 0 {
		return &ValidationError{
			Code:       422,
			Violations: violations,
		}
	}
	return nil
}
