package protocol

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

var (
	tier2ForbiddenTokens = []string{
		"100vh",
		"h-screen",
		"allow-same-origin",
		"http://",
		"https://",
	}

	requiredSelfPrLayers = []string{
		"privacy_scan",
		"arch_check",
		"unit_and_contract_tests",
		"shadow_replay",
	}
)

func ParseChannel(raw string) (Channel, error) {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case string(ChannelDev):
		return ChannelDev, nil
	case string(ChannelStable):
		return ChannelStable, nil
	default:
		return "", fmt.Errorf("invalid channel %q: expected dev or stable", raw)
	}
}

func ResolveChannelSpec(homeDir string, ch Channel) (ChannelSpec, error) {
	if strings.TrimSpace(homeDir) == "" {
		return ChannelSpec{}, errors.New("homeDir must be non-empty")
	}
	cleanHome := filepath.Clean(homeDir)
	switch ch {
	case ChannelDev:
		profileDir := filepath.Join(cleanHome, ".animus-dev")
		runDir := filepath.Join(profileDir, "run")
		return ChannelSpec{
			Channel:          ChannelDev,
			ProfileDir:       profileDir,
			ConfigFile:       filepath.Join(profileDir, "config.toml"),
			RunDir:           runDir,
			UDSSocketPath:    filepath.Join(runDir, "animus-daemon.sock"),
			MCPUDSSocketPath: filepath.Join(runDir, "animus-mcp.sock"),
			CASDir:           filepath.Join(profileDir, "cas"),
			TracesDir:        filepath.Join(profileDir, "traces"),
			PluginsDir:       filepath.Join(profileDir, "plugins"),
			BackupsDir:       filepath.Join(profileDir, "backups"),
			GeminiDir:        filepath.Join(profileDir, "gemini"),
			AppDataDir:       "antigravity-acp-dev",
			HTTPPort:         17421,
			HTTPBindAddr:     "127.0.0.1:17421",
			DaemonBinaryName: "animus-daemon-dev",
			SystemdService:   "animus-daemon-dev.service",
			LaunchdPlist:     "wiki.veritas.animus.dev.daemon.plist",
			MacOSAppName:     "Animus Dev.app",
			MacOSBundleID:    "wiki.veritas.animus.dev",
		}, nil
	case ChannelStable:
		profileDir := filepath.Join(cleanHome, ".animus")
		runDir := filepath.Join(profileDir, "run")
		return ChannelSpec{
			Channel:          ChannelStable,
			ProfileDir:       profileDir,
			ConfigFile:       filepath.Join(profileDir, "config.toml"),
			RunDir:           runDir,
			UDSSocketPath:    filepath.Join(runDir, "animus-daemon.sock"),
			MCPUDSSocketPath: filepath.Join(runDir, "animus-mcp.sock"),
			CASDir:           filepath.Join(profileDir, "cas"),
			TracesDir:        filepath.Join(profileDir, "traces"),
			PluginsDir:       filepath.Join(profileDir, "plugins"),
			BackupsDir:       filepath.Join(profileDir, "backups"),
			GeminiDir:        filepath.Join(profileDir, "gemini"),
			AppDataDir:       "antigravity-acp-stable",
			HTTPPort:         17420,
			HTTPBindAddr:     "127.0.0.1:17420",
			DaemonBinaryName: "animus-daemon",
			SystemdService:   "animus-daemon.service",
			LaunchdPlist:     "wiki.veritas.animus.daemon.plist",
			MacOSAppName:     "Animus.app",
			MacOSBundleID:    "wiki.veritas.animus",
		}, nil
	default:
		return ChannelSpec{}, fmt.Errorf("unsupported channel %q", ch)
	}
}

func ValidateChannelProfileDir(ch Channel, candidateProfileDir string) error {
	if _, err := ParseChannel(string(ch)); err != nil {
		return err
	}
	if strings.TrimSpace(candidateProfileDir) == "" {
		return errors.New("profileDir must be non-empty")
	}
	cleaned := filepath.Clean(candidateProfileDir)
	segments := strings.Split(filepath.ToSlash(cleaned), "/")
	for _, seg := range segments {
		if ch == ChannelDev && seg == ".animus" {
			return fmt.Errorf("cross-channel profileDir rejected for dev: %s", candidateProfileDir)
		}
		if ch == ChannelStable && seg == ".animus-dev" {
			return fmt.Errorf("cross-channel profileDir rejected for stable: %s", candidateProfileDir)
		}
	}
	return nil
}

func ValidateTier2HTML(html string) error {
	if len(html) > MaxTier2HTMLBytes {
		return fmt.Errorf("tier2 html exceeds max %d bytes", MaxTier2HTMLBytes)
	}
	lower := strings.ToLower(html)
	for _, token := range tier2ForbiddenTokens {
		if strings.Contains(lower, token) {
			return fmt.Errorf("tier2 html contains forbidden token %q", token)
		}
	}
	return nil
}

func ValidateTier2Widget(w Tier2Widget, maxInlineHeightPx int) error {
	if maxInlineHeightPx <= 0 {
		maxInlineHeightPx = DefaultMaxInlineHeightPx
	}
	maxAllowed := maxInlineHeightPx * 4
	if w.MaxHeightPx != nil {
		if *w.MaxHeightPx <= 0 || *w.MaxHeightPx > maxAllowed {
			return fmt.Errorf("tier2 widget max_height_px %d out of bounds (1..%d)", *w.MaxHeightPx, maxAllowed)
		}
	}
	switch w.Kind {
	case "ui_template":
		if !strings.HasPrefix(w.TemplateURI, "ui://") {
			return fmt.Errorf("ui_template uri must start with ui://, got %q", w.TemplateURI)
		}
		return nil
	case "html_widget":
		if strings.TrimSpace(w.Summary) == "" {
			return errors.New("html_widget must provide a non-empty summary")
		}
		return ValidateTier2HTML(w.HTML)
	default:
		return fmt.Errorf("unknown tier2 widget kind %q", w.Kind)
	}
}

func VerifyApprovalAttestation(att ApprovalAttestation, pubKeyB64URL string) error {
	if att.Alg != "EdDSA" {
		return fmt.Errorf("unsupported attestation alg %q", att.Alg)
	}
	canonical, err := crypto.CanonicalizeValue(att.Payload)
	if err != nil {
		return err
	}
	signingInput := ApprovalAttestationDomain + canonical
	return crypto.VerifyB64URL(pubKeyB64URL, []byte(signingInput), att.Signature)
}

func ValidateAiMemoryFrame(frame AiMemoryFrame) error {
	if frame.MaxBytes <= 0 {
		return errors.New("ai memory frame maxBytes must be > 0")
	}
	if frame.UsedBytes < 0 || frame.UsedBytes > frame.MaxBytes {
		return fmt.Errorf("ai memory frame usedBytes %d exceeds maxBytes %d", frame.UsedBytes, frame.MaxBytes)
	}
	totalSlotBytes := 0
	seenDynamic := false
	for _, slot := range frame.Slots {
		if slot.ByteLen < 0 {
			return fmt.Errorf("slot %s has negative byteLen", slot.SlotID)
		}
		totalSlotBytes += slot.ByteLen
		if slot.StablePrefix {
			if seenDynamic {
				return fmt.Errorf("stable prefix slot %s appeared after dynamic slot", slot.SlotID)
			}
		} else {
			seenDynamic = true
		}
	}
	if totalSlotBytes > frame.MaxBytes {
		return fmt.Errorf("slot byte total %d exceeds maxBytes %d", totalSlotBytes, frame.MaxBytes)
	}
	return nil
}

func ValidateSelfPrRun(run SelfPrRun) error {
	if run.AttributionVerdict != "attributed" {
		return fmt.Errorf("self-PR attribution verdict must be attributed, got %q", run.AttributionVerdict)
	}
	passedByLayer := make(map[string]bool, len(run.VerificationLayers))
	for _, layer := range run.VerificationLayers {
		if !layer.Passed {
			return fmt.Errorf("verification layer %q failed", layer.Layer)
		}
		passedByLayer[layer.Layer] = true
	}
	for _, req := range requiredSelfPrLayers {
		if !passedByLayer[req] {
			return fmt.Errorf("missing required verification layer %q", req)
		}
	}
	return nil
}

func CanonicalizeSealedEnvelopeAAD(env NoemaSealedEnvelope) (string, string, error) {
	aadObj := map[string]any{
		"cognitivePrefixHash": env.CognitivePrefixHash,
		"envelopeId":          env.EnvelopeID,
		"fencingEpoch":        env.FencingEpoch,
		"fieldRootId":         env.FieldRootID,
		"protocol":            env.Protocol,
		"ratchetStep":         env.RatchetStep,
		"receiverLocusId":     env.ReceiverLocusID,
		"senderLocusId":       env.SenderLocusID,
		"sentAt":              env.SentAt,
		"sessionId":           env.SessionID,
		"taskLineageHash":     env.TaskLineageHash,
	}
	if env.DHRatchetPkB64 != "" {
		aadObj["dhRatchetPkB64"] = env.DHRatchetPkB64
	}
	canonicalJSON, err := crypto.CanonicalizeValue(aadObj)
	if err != nil {
		return "", "", err
	}
	canonical := NoemaEnvelopeAADDomain + "\n" + canonicalJSON
	sum := sha256.Sum256([]byte(canonical))
	return canonical, hex.EncodeToString(sum[:]), nil
}

func ValidateSealedEnvelope(env NoemaSealedEnvelope) error {
	if env.Protocol != NoemaCipherProtocol {
		return fmt.Errorf("unsupported noema protocol %q", env.Protocol)
	}
	requiredStrings := []struct {
		name  string
		value string
	}{
		{"envelopeId", env.EnvelopeID},
		{"fieldRootId", env.FieldRootID},
		{"sessionId", env.SessionID},
		{"senderLocusId", env.SenderLocusID},
		{"receiverLocusId", env.ReceiverLocusID},
		{"taskLineageHash", env.TaskLineageHash},
		{"sentAt", env.SentAt},
	}
	for _, field := range requiredStrings {
		if strings.TrimSpace(field.value) == "" {
			return fmt.Errorf("noema envelope missing required field %s", field.name)
		}
	}
	if err := validateBase64Present("nonceB64", env.NonceB64); err != nil {
		return err
	}
	if err := validateBase64Present("ciphertextB64", env.CiphertextB64); err != nil {
		return err
	}
	if env.DHRatchetPkB64 != "" {
		if err := validateBase64Present("dhRatchetPkB64", env.DHRatchetPkB64); err != nil {
			return err
		}
	}
	if !isHex64(env.CognitivePrefixHash) {
		return errors.New("noema envelope cognitivePrefixHash must be 64-char hex")
	}
	if !isHex64(env.AADDigestHex) {
		return errors.New("noema envelope aadDigestHex must be 64-char hex")
	}
	_, expectedDigest, err := CanonicalizeSealedEnvelopeAAD(env)
	if err != nil {
		return err
	}
	if !strings.EqualFold(env.AADDigestHex, expectedDigest) {
		return fmt.Errorf("noema envelope aadDigestHex mismatch: got %s, want %s", env.AADDigestHex, expectedDigest)
	}
	return nil
}

func ValidateLineageDelegation(child, parent LocusLineageCert) error {
	if child.FieldRootID != parent.FieldRootID {
		return errors.New("lineage delegation fieldRootId mismatch")
	}
	if child.ParentLocusID != parent.LocusID {
		return errors.New("lineage delegation parentLocusId mismatch")
	}
	if child.LineageDepth != parent.LineageDepth+1 {
		return errors.New("lineage delegation depth must increment by 1")
	}
	c := child.Capabilities
	p := parent.Capabilities
	if (c.CanReadMemory && !p.CanReadMemory) ||
		(c.CanMutateCode && !p.CanMutateCode) ||
		(c.CanSpawn && !p.CanSpawn) ||
		(c.CanPromotePrime && !p.CanPromotePrime) ||
		(c.CanHotUpgrade && !p.CanHotUpgrade) {
		return errors.New("lineage delegation capability escalation rejected")
	}
	return nil
}

func ValidateMitosisUpgradeRun(run MitosisUpgradeRun) error {
	if strings.TrimSpace(run.RunID) == "" || strings.TrimSpace(run.FieldRootID) == "" {
		return errors.New("mitosis run missing runId or fieldRootId")
	}
	if run.CurrentEpoch < run.StartEpoch {
		return errors.New("mitosis run currentEpoch regressed below startEpoch")
	}
	if run.DroppedRequests != 0 {
		return fmt.Errorf("mitosis run dropped %d requests (zero-downtime violated)", run.DroppedRequests)
	}
	if run.Stage != "primary_reclaimed" && run.Stage != "rolled_back_to_shadow" {
		return fmt.Errorf("mitosis run did not converge cleanly: stage=%q", run.Stage)
	}
	return nil
}

func validateBase64Present(name, raw string) error {
	if strings.TrimSpace(raw) == "" {
		return fmt.Errorf("noema envelope %s must be non-empty", name)
	}
	decoded, err := base64.RawURLEncoding.DecodeString(raw)
	if err != nil {
		decoded, err = base64.StdEncoding.DecodeString(raw)
	}
	if err != nil || len(decoded) == 0 {
		return fmt.Errorf("noema envelope %s is not valid base64", name)
	}
	return nil
}

func isHex64(s string) bool {
	if len(s) != 64 {
		return false
	}
	_, err := hex.DecodeString(s)
	return err == nil
}
