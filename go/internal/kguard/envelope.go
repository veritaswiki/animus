package kguard

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"
)

var forbiddenScheduleKeys = map[string]struct{}{
	"schedule":        {},
	"scheduled":       {},
	"scheduledat":     {},
	"cron":            {},
	"cronexpr":        {},
	"calendar":        {},
	"calendardate":    {},
	"deadline":        {},
	"duedate":         {},
	"killdate":        {},
	"targetdate":      {},
	"sunsetdate":      {},
	"retiredate":      {},
	"retirementdate":  {},
	"deprecationdate": {},
	"milestonedate":   {},
	"releasedate":     {},
	"eta":             {},
	"etadays":         {},
	"efforthours":     {},
	"durationdays":    {},
	"timeline":        {},
	"quarter":         {},
	"sprint":          {},
	"humantime":       {},
	"wallclock":       {},
	"dayofweek":       {},
	"timeofday":       {},
}

func normalizeScheduleKey(key string) string {
	s := strings.ToLower(strings.TrimSpace(key))
	s = strings.ReplaceAll(s, "_", "")
	s = strings.ReplaceAll(s, "-", "")
	s = strings.ReplaceAll(s, " ", "")
	return s
}

func isForbiddenScheduleKey(key string) bool {
	norm := normalizeScheduleKey(key)
	if norm == "" {
		return false
	}
	if _, ok := forbiddenScheduleKeys[norm]; ok {
		return true
	}
	for _, suf := range []string{"date", "schedule", "deadline", "calendar", "cron"} {
		if strings.HasSuffix(norm, suf) {
			return true
		}
	}
	return false
}

func findForbiddenScheduleKey(v any) (string, bool) {
	switch node := v.(type) {
	case map[string]any:
		for k, val := range node {
			if isForbiddenScheduleKey(k) {
				return k, true
			}
			if found, ok := findForbiddenScheduleKey(val); ok {
				return found, true
			}
		}
	case []any:
		for _, item := range node {
			if found, ok := findForbiddenScheduleKey(item); ok {
				return found, true
			}
		}
	}
	return "", false
}

func findBypassMarkerInTree(v any) (string, bool) {
	switch node := v.(type) {
	case string:
		return ContainsInlineBypassToken(node, nil)
	case map[string]any:
		for k, val := range node {
			if m, ok := ContainsInlineBypassToken(k, nil); ok {
				return m, true
			}
			if k == "blockedBypassMarkers" || k == "blocked_bypass_markers" {
				continue
			}
			if m, ok := findBypassMarkerInTree(val); ok {
				return m, true
			}
		}
	case []any:
		for _, item := range node {
			if m, ok := findBypassMarkerInTree(item); ok {
				return m, true
			}
		}
	}
	return "", false
}

func DefaultPolicyEnvelopeV2() PolicyEnvelopeV2 {
	return PolicyEnvelopeV2{
		SchemaVersion:            2,
		RepoVisibility:           map[string]RepoVisibility{},
		BuildFileLock:            DefaultBuildFileLockPolicy(),
		RequireSignedReceipt:     true,
		AllowedPublicEgressRepos: []string{},
		BlockedBypassMarkers:     []string{},
	}
}

func parseRepoVisibility(raw string) RepoVisibility {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case string(RepoVisibilityPublic):
		return RepoVisibilityPublic
	case string(RepoVisibilityPrivate):
		return RepoVisibilityPrivate
	default:
		return RepoVisibilityLocalOnly
	}
}

func lookupAny(m map[string]any, keys ...string) (any, bool) {
	for _, k := range keys {
		if v, ok := m[k]; ok {
			return v, true
		}
	}
	return nil, false
}

func asString(v any) (string, bool) {
	s, ok := v.(string)
	return s, ok
}

func asBool(v any) (bool, bool) {
	b, ok := v.(bool)
	return b, ok
}

func asInt(v any) (int, bool) {
	switch n := v.(type) {
	case float64:
		return int(n), true
	case int:
		return n, true
	case int64:
		return int(n), true
	case json.Number:
		i, err := n.Int64()
		return int(i), err == nil
	default:
		return 0, false
	}
}

func asStringSlice(v any) ([]string, bool) {
	rawList, ok := v.([]any)
	if !ok {
		return nil, false
	}
	out := make([]string, 0, len(rawList))
	for _, item := range rawList {
		s, ok := item.(string)
		if !ok {
			return nil, false
		}
		out = append(out, s)
	}
	return out, true
}

func mergeRepositoriesField(dst map[string]RepoVisibility, raw any) error {
	switch node := raw.(type) {
	case map[string]any:
		for k, val := range node {
			repoKey := strings.TrimSpace(k)
			if repoKey == "" {
				continue
			}
			switch typed := val.(type) {
			case string:
				dst[repoKey] = parseRepoVisibility(typed)
			case []any:
				vis := parseRepoVisibility(repoKey)
				for _, item := range typed {
					repoName, ok := item.(string)
					if !ok {
						return fmt.Errorf("%s: invalid repository list entry", DenyMalformedInput)
					}
					trimmed := strings.TrimSpace(repoName)
					if trimmed != "" {
						dst[trimmed] = vis
					}
				}
			case map[string]any:
				vis := RepoVisibilityLocalOnly
				if vRaw, ok := lookupAny(typed, "visibility", "repoVisibility", "repo_visibility"); ok {
					if vs, ok := asString(vRaw); ok {
						vis = parseRepoVisibility(vs)
					}
				}
				dst[repoKey] = vis
			default:
				return fmt.Errorf("%s: unsupported repository entry type", DenyMalformedInput)
			}
		}
		return nil
	case []any:
		for _, item := range node {
			obj, ok := item.(map[string]any)
			if !ok {
				return fmt.Errorf("%s: repository entry must be object", DenyMalformedInput)
			}
			nameRaw, ok := lookupAny(obj, "repo", "name", "repository")
			if !ok {
				return fmt.Errorf("%s: repository entry missing name", DenyMalformedInput)
			}
			name, ok := asString(nameRaw)
			if !ok || strings.TrimSpace(name) == "" {
				return fmt.Errorf("%s: invalid repository name", DenyMalformedInput)
			}
			vis := RepoVisibilityLocalOnly
			if vRaw, ok := lookupAny(obj, "visibility", "repoVisibility", "repo_visibility"); ok {
				if vs, ok := asString(vRaw); ok {
					vis = parseRepoVisibility(vs)
				}
			}
			dst[strings.TrimSpace(name)] = vis
		}
		return nil
	default:
		return fmt.Errorf("%s: invalid repositories section", DenyMalformedInput)
	}
}

func LoadPolicyEnvelopeV2(raw []byte) (PolicyEnvelopeV2, error) {
	if len(strings.TrimSpace(string(raw))) == 0 {
		return PolicyEnvelopeV2{}, fmt.Errorf("%s: empty policy envelope", DenyMalformedInput)
	}
	var root map[string]any
	if err := json.Unmarshal(raw, &root); err != nil {
		return PolicyEnvelopeV2{}, fmt.Errorf("%s: %w", DenyMalformedInput, err)
	}
	if root == nil {
		return PolicyEnvelopeV2{}, fmt.Errorf("%s: null policy envelope", DenyMalformedInput)
	}
	if key, found := findForbiddenScheduleKey(root); found {
		return PolicyEnvelopeV2{}, fmt.Errorf("%s: forbidden schedule field %q", DenyForbiddenScheduleField, key)
	}
	if marker, found := findBypassMarkerInTree(root); found {
		return PolicyEnvelopeV2{}, fmt.Errorf("%s: inline bypass marker %q", DenyInlineBypassToken, marker)
	}

	env := DefaultPolicyEnvelopeV2()

	if v, ok := lookupAny(root, "schemaVersion", "schema_version"); ok {
		if n, ok := asInt(v); ok && n > 0 {
			env.SchemaVersion = uint32(n)
		}
	}
	if v, ok := lookupAny(root, "envelopeId", "envelope_id"); ok {
		if s, ok := asString(v); ok {
			env.EnvelopeID = strings.TrimSpace(s)
		}
	}
	if v, ok := lookupAny(root, "taskId", "task_id"); ok {
		if s, ok := asString(v); ok {
			env.TaskID = strings.TrimSpace(s)
		}
	}
	if v, ok := lookupAny(root, "issuedAtUtc", "issued_at_utc"); ok {
		if s, ok := asString(v); ok {
			env.IssuedAtUTC = strings.TrimSpace(s)
		}
	}
	if v, ok := lookupAny(root, "expiresAtUtc", "expires_at_utc"); ok {
		if s, ok := asString(v); ok {
			env.ExpiresAtUTC = strings.TrimSpace(s)
		}
	}
	if v, ok := lookupAny(root, "requireSignedReceipt", "require_signed_receipt"); ok {
		if b, ok := asBool(v); ok {
			env.RequireSignedReceipt = b
		}
	}
	if v, ok := lookupAny(root, "maxStdinBytes", "max_stdin_bytes"); ok {
		if n, ok := asInt(v); ok && n > 0 {
			env.MaxStdinBytes = n
		}
	}
	if v, ok := lookupAny(root, "allowedPublicEgressRepos", "allowed_public_egress_repos"); ok {
		if list, ok := asStringSlice(v); ok {
			env.AllowedPublicEgressRepos = list
		} else {
			return PolicyEnvelopeV2{}, fmt.Errorf("%s: allowedPublicEgressRepos must be string array", DenyMalformedInput)
		}
	}
	if v, ok := lookupAny(root, "blockedBypassMarkers", "blocked_bypass_markers"); ok {
		if list, ok := asStringSlice(v); ok {
			env.BlockedBypassMarkers = list
		} else {
			return PolicyEnvelopeV2{}, fmt.Errorf("%s: blockedBypassMarkers must be string array", DenyMalformedInput)
		}
	}
	if v, ok := lookupAny(root, "buildFileLock", "build_file_lock"); ok {
		if obj, ok := v.(map[string]any); ok {
			if ef, ok := lookupAny(obj, "enforceFailClosed", "enforce_fail_closed", "enabled"); ok {
				if b, ok := asBool(ef); ok {
					env.BuildFileLock.EnforceFailClosed = b
				}
			}
			if lp, ok := lookupAny(obj, "lockedPatterns", "locked_patterns", "lockedPaths", "locked_paths"); ok {
				if list, ok := asStringSlice(lp); ok {
					env.BuildFileLock.LockedPatterns = list
				} else {
					return PolicyEnvelopeV2{}, fmt.Errorf("%s: lockedPatterns must be string array", DenyMalformedInput)
				}
			}
			if au, ok := lookupAny(obj, "allowUnlockedPaths", "allow_unlocked_paths"); ok {
				if list, ok := asStringSlice(au); ok {
					env.BuildFileLock.AllowUnlockedPaths = list
				} else {
					return PolicyEnvelopeV2{}, fmt.Errorf("%s: allowUnlockedPaths must be string array", DenyMalformedInput)
				}
			}
		}
	}
	if v, ok := lookupAny(root, "repoVisibility", "repo_visibility"); ok {
		if err := mergeRepositoriesField(env.RepoVisibility, v); err != nil {
			return PolicyEnvelopeV2{}, err
		}
	}
	if v, ok := lookupAny(root, "repositories"); ok {
		if err := mergeRepositoriesField(env.RepoVisibility, v); err != nil {
			return PolicyEnvelopeV2{}, err
		}
	}

	return env, nil
}

func LoadPolicyEnvelopeFile(path string) (PolicyEnvelopeV2, error) {
	if strings.TrimSpace(path) == "" {
		return PolicyEnvelopeV2{}, errors.New(DenyMalformedInput + ": empty envelope path")
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return PolicyEnvelopeV2{}, err
	}
	return LoadPolicyEnvelopeV2(raw)
}

func (e PolicyEnvelopeV2) ResolveRepoVisibility(repo string) RepoVisibility {
	key := strings.TrimSpace(repo)
	if key == "" || len(e.RepoVisibility) == 0 {
		return RepoVisibilityLocalOnly
	}
	if vis, ok := e.RepoVisibility[key]; ok {
		return parseRepoVisibility(string(vis))
	}
	return RepoVisibilityLocalOnly
}
