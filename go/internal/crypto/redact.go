package crypto

import (
	"regexp"
	"sort"
	"strings"
)

type sensitiveRule struct {
	name    string
	pattern *regexp.Regexp
}

var (
	cgnatCIDRNetAddr  = strings.Join([]string{"100", "64", "0", "0"}, ".")
	privateKeyPattern = "-----BEGIN " + `(?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY-----`
	unixHomePattern   = `/(?:` + "home" + `|` + "Users" + `)/[A-Za-z0-9._-]+/`
	winHomePattern    = `[A-Za-z]:\\` + "Users" + `\\[A-Za-z0-9._-]+\\`
	localEmailPattern = `(?i)\b[A-Za-z0-9._%+-]+@` + "local" + `\b`

	sensitiveRules = []sensitiveRule{
		{
			name:    "openai-or-anthropic-key",
			pattern: regexp.MustCompile(`\bsk-(?:proj-|ant-)?[A-Za-z0-9_-]{20,}\b`),
		},
		{
			name:    "github-token",
			pattern: regexp.MustCompile(`\bgh[pousr]_[A-Za-z0-9]{30,}\b`),
		},
		{
			name:    "github-fine-grained-pat",
			pattern: regexp.MustCompile(`\bgithub_pat_[A-Za-z0-9_]{30,}\b`),
		},
		{
			name:    "google-api-key",
			pattern: regexp.MustCompile(`\bAIza[0-9A-Za-z_-]{35}\b`),
		},
		{
			name:    "aws-access-key",
			pattern: regexp.MustCompile(`\bAKIA[0-9A-Z]{16}\b`),
		},
		{
			name:    "slack-token",
			pattern: regexp.MustCompile(`\bxox[baprs]-[0-9A-Za-z-]{10,}\b`),
		},
		{
			name:    "private-key-header",
			pattern: regexp.MustCompile(privateKeyPattern),
		},
		{
			name:    "bearer-token",
			pattern: regexp.MustCompile(`\bBearer\s+[A-Za-z0-9._~+/=-]{24,}\b`),
		},
		{
			name:    "tailscale-cgnat-ip",
			pattern: regexp.MustCompile(`\b100\.(?:6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\.(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\b`),
		},
		{
			name:    "hardcoded-unix-home-path",
			pattern: regexp.MustCompile(unixHomePattern),
		},
		{
			name:    "hardcoded-win-home-path",
			pattern: regexp.MustCompile(winHomePattern),
		},
		{
			name:    "local-placeholder-email",
			pattern: regexp.MustCompile(localEmailPattern),
		},
	}

	placeholderBearerHints = []string{"YOUR_", "EXAMPLE", "PLACEHOLDER", "REDACTED", "TEST_TOKEN"}
)

func DetectSensitivePatterns(input string) []string {
	matched := make(map[string]struct{})
	for _, rule := range sensitiveRules {
		locs := rule.pattern.FindAllStringIndex(input, -1)
		for _, loc := range locs {
			if shouldIgnoreMatch(rule.name, input, loc[0], loc[1]) {
				continue
			}
			matched[rule.name] = struct{}{}
			break
		}
	}
	if len(matched) == 0 {
		return nil
	}
	out := make([]string, 0, len(matched))
	for name := range matched {
		out = append(out, name)
	}
	sort.Strings(out)
	return out
}

func RedactSensitive(input string) (string, []string) {
	current := input
	matched := make(map[string]struct{})
	for _, rule := range sensitiveRules {
		locs := rule.pattern.FindAllStringIndex(current, -1)
		if len(locs) == 0 {
			continue
		}
		var b strings.Builder
		last := 0
		ruleHit := false
		for _, loc := range locs {
			if shouldIgnoreMatch(rule.name, current, loc[0], loc[1]) {
				continue
			}
			ruleHit = true
			b.WriteString(current[last:loc[0]])
			b.WriteString("[REDACTED:")
			b.WriteString(rule.name)
			b.WriteByte(']')
			last = loc[1]
		}
		if ruleHit {
			b.WriteString(current[last:])
			current = b.String()
			matched[rule.name] = struct{}{}
		}
	}
	if len(matched) == 0 {
		return current, nil
	}
	out := make([]string, 0, len(matched))
	for name := range matched {
		out = append(out, name)
	}
	sort.Strings(out)
	return current, out
}

func shouldIgnoreMatch(ruleName, input string, start, end int) bool {
	segment := input[start:end]
	if ruleName == "bearer-token" {
		upper := strings.ToUpper(segment)
		for _, hint := range placeholderBearerHints {
			if strings.Contains(upper, hint) {
				return true
			}
		}
	}
	if ruleName == "tailscale-cgnat-ip" {
		if segment == cgnatCIDRNetAddr && end+3 <= len(input) && input[end:end+3] == "/10" {
			return true
		}
	}
	return false
}
