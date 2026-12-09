package protocol

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"sync"
	"testing"
	"time"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

func loadGoldenFile(t *testing.T, name string) []byte {
	t.Helper()
	p := filepath.Join("..", "..", "..", "contracts", "golden", name)
	data, err := os.ReadFile(p)
	if err != nil {
		pAlt := filepath.Join("..", "..", "contracts", "golden", name)
		data, err = os.ReadFile(pAlt)
		if err != nil {
			t.Fatalf("read golden file %s failed: %v", name, err)
		}
	}
	return data
}

func TestGoldenChannelSpecs(t *testing.T) {
	var doc struct {
		SampleHomeDir string                 `json:"sampleHomeDir"`
		Channels      map[string]ChannelSpec `json:"channels"`
		EnvVars       struct {
			Channel    string `json:"channel"`
			ProfileDir string `json:"profileDir"`
		} `json:"envVars"`
		CrossChannelRejectCases []struct {
			CandidateProfileDir string  `json:"candidateProfileDir"`
			Channel             Channel `json:"channel"`
		} `json:"crossChannelRejectCases"`
		InvalidChannelInputs []string `json:"invalidChannelInputs"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "channel-specs.json"), &doc); err != nil {
		t.Fatalf("unmarshal channel-specs.json: %v", err)
	}
	if doc.EnvVars.Channel != EnvChannel || doc.EnvVars.ProfileDir != EnvProfileDir {
		t.Fatalf("envVars mismatch: %+v", doc.EnvVars)
	}
	for name, expected := range doc.Channels {
		ch, err := ParseChannel(name)
		if err != nil {
			t.Fatalf("ParseChannel(%q) error: %v", name, err)
		}
		got, err := ResolveChannelSpec(doc.SampleHomeDir, ch)
		if err != nil {
			t.Fatalf("ResolveChannelSpec(%q) error: %v", name, err)
		}
		if !reflect.DeepEqual(got, expected) {
			t.Fatalf("channel %s spec mismatch:\ngot:  %+v\nwant: %+v", name, got, expected)
		}
		if err := ValidateChannelProfileDir(ch, expected.ProfileDir); err != nil {
			t.Fatalf("valid profileDir rejected for %s: %v", name, err)
		}
	}
	for _, bad := range doc.CrossChannelRejectCases {
		if err := ValidateChannelProfileDir(bad.Channel, bad.CandidateProfileDir); err == nil {
			t.Fatalf("expected cross-channel rejection for channel=%s dir=%s", bad.Channel, bad.CandidateProfileDir)
		}
	}
	for _, badCh := range doc.InvalidChannelInputs {
		if _, err := ParseChannel(badCh); err == nil {
			t.Fatalf("expected ParseChannel(%q) to fail", badCh)
		}
	}
}

func TestGoldenGenUICards(t *testing.T) {
	var doc struct {
		CardSchemaAll7   GenUICard     `json:"cardSchemaAll7"`
		GenUIModes       []GenUIMode   `json:"genUiModes"`
		UIArtifactRef    UIArtifactRef `json:"uiArtifactRef"`
		Tier2Constraints struct {
			DefaultMaxInlineHeightPx int    `json:"defaultMaxInlineHeightPx"`
			IframeSandbox            string `json:"iframeSandbox"`
			MaxHTMLBytes             int    `json:"maxHtmlBytes"`
			SrcdocCSP                string `json:"srcdocCsp"`
		} `json:"tier2Constraints"`
		Tier2ValidWidgets   []Tier2Widget `json:"tier2ValidWidgets"`
		Tier2InvalidWidgets []Tier2Widget `json:"tier2InvalidWidgets"`
		Tier2InvalidHTML    []struct {
			ID            string `json:"id"`
			HTML          string `json:"html"`
			ExpectedToken string `json:"expectedToken"`
		} `json:"tier2InvalidHtmlCases"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "genui-cards.json"), &doc); err != nil {
		t.Fatalf("unmarshal genui-cards.json: %v", err)
	}
	if len(doc.CardSchemaAll7.Blocks) != 7 {
		t.Fatalf("expected 7 blocks in cardSchemaAll7, got %d", len(doc.CardSchemaAll7.Blocks))
	}
	if doc.Tier2Constraints.MaxHTMLBytes != MaxTier2HTMLBytes ||
		doc.Tier2Constraints.IframeSandbox != Tier2IframeSandbox ||
		doc.Tier2Constraints.SrcdocCSP != Tier2SrcdocCSP ||
		doc.Tier2Constraints.DefaultMaxInlineHeightPx != DefaultMaxInlineHeightPx {
		t.Fatalf("tier2 constraints mismatch: %+v", doc.Tier2Constraints)
	}
	for _, w := range doc.Tier2ValidWidgets {
		if err := ValidateTier2Widget(w, DefaultMaxInlineHeightPx); err != nil {
			t.Fatalf("valid widget %q rejected: %v", w.Title, err)
		}
	}
	for _, w := range doc.Tier2InvalidWidgets {
		if err := ValidateTier2Widget(w, DefaultMaxInlineHeightPx); err == nil {
			t.Fatalf("invalid widget %q unexpectedly accepted", w.Title)
		}
	}
	for _, c := range doc.Tier2InvalidHTML {
		if err := ValidateTier2HTML(c.HTML); err == nil {
			t.Fatalf("invalid html case %s unexpectedly accepted", c.ID)
		}
	}
}

func TestGoldenA2AV1(t *testing.T) {
	var doc struct {
		AgentCard          AgentCard          `json:"agentCard"`
		ApprovalChallenge  ApprovalChallenge  `json:"approvalChallenge"`
		SendMessageRequest SendMessageRequest `json:"sendMessageRequest"`
		SendMessageResps   struct {
			Message SendMessageResponse `json:"message"`
			Task    SendMessageResponse `json:"task"`
		} `json:"sendMessageResponses"`
		StreamResponses []StreamResponse `json:"streamResponses"`
		Constants       struct {
			AgentCardWellKnownPath string         `json:"agentCardWellKnownPath"`
			HeaderVersion          string         `json:"headerVersion"`
			HeaderExtensions       string         `json:"headerExtensions"`
			JSONRPCVersion         string         `json:"jsonRpcVersion"`
			MediaType              string         `json:"mediaType"`
			WireVersion            string         `json:"wireVersion"`
			SpecRelease            string         `json:"specRelease"`
			ErrorCodes             map[string]int `json:"errorCodes"`
		} `json:"constants"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "a2a-v1.json"), &doc); err != nil {
		t.Fatalf("unmarshal a2a-v1.json: %v", err)
	}
	if doc.Constants.AgentCardWellKnownPath != A2AWellKnownPath ||
		doc.Constants.HeaderVersion != A2AHeaderVersion ||
		doc.Constants.HeaderExtensions != A2AHeaderExtensions ||
		doc.Constants.JSONRPCVersion != A2AJSONRPCVersion ||
		doc.Constants.MediaType != A2AMediaType ||
		doc.Constants.WireVersion != A2AWireVersion ||
		doc.Constants.SpecRelease != A2ASpecRelease {
		t.Fatalf("a2a constants mismatch: %+v", doc.Constants)
	}
	if doc.Constants.ErrorCodes["approvalRequired"] != A2AErrorApprovalRequired ||
		doc.Constants.ErrorCodes["harnessOffline"] != A2AErrorHarnessOffline {
		t.Fatalf("a2a error codes mismatch")
	}
	if doc.AgentCard.Name == "" || len(doc.AgentCard.SupportedInterfaces) < 2 {
		t.Fatalf("invalid agentCard: %+v", doc.AgentCard)
	}
	if doc.ApprovalChallenge.ApprovalID == "" || doc.SendMessageRequest.Message.MessageID == "" {
		t.Fatalf("invalid a2a challenge or sendMessageRequest")
	}
	if doc.SendMessageResps.Message.Message == nil || doc.SendMessageResps.Task.Task == nil {
		t.Fatalf("invalid sendMessageResponses")
	}
	if len(doc.StreamResponses) != 4 {
		t.Fatalf("expected 4 streamResponses, got %d", len(doc.StreamResponses))
	}
}

func TestGoldenDaemonAPI(t *testing.T) {
	var doc struct {
		HealthResponse        HealthResponse        `json:"healthResponse"`
		OpsStatusResponse     OpsStatusResponse     `json:"opsStatusResponse"`
		ApprovalDecideRequest ApprovalDecideRequest `json:"approvalDecideRequest"`
		StreamEvents          []DaemonStreamEvent   `json:"streamEvents"`
		ThinkingDelta         DaemonStreamEvent     `json:"thinkingDelta"`
		ThinkingSummary       DaemonStreamEvent     `json:"thinkingSummary"`
		ToolActivityGroup     DaemonStreamEvent     `json:"toolActivityGroup"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "daemon-api.json"), &doc); err != nil {
		t.Fatalf("unmarshal daemon-api.json: %v", err)
	}
	if doc.HealthResponse.Status != "ok" || doc.OpsStatusResponse.DaemonBinaryName != "animus-daemon-dev" {
		t.Fatalf("unexpected health/ops response")
	}
	if doc.ApprovalDecideRequest.Attestation == nil || len(doc.StreamEvents) == 0 {
		t.Fatalf("missing attestation or stream events")
	}
	if doc.ThinkingDelta.Event != "thinking_delta" ||
		doc.ThinkingSummary.Event != "thinking_summary" ||
		doc.ToolActivityGroup.Event != "tool_activity_group" {
		t.Fatalf("unexpected thinking/tool activity events")
	}
}

func TestGoldenApprovalAttestationVector(t *testing.T) {
	var doc struct {
		Domain                string              `json:"domain"`
		PublicKeyB64URL       string              `json:"publicKeyB64Url"`
		CanonicalJCSPayload   string              `json:"canonicalJcsPayload"`
		SigningInputUTF8      string              `json:"signingInputUtf8"`
		SigningInputSHA256Hex string              `json:"signingInputSha256Hex"`
		Attestation           ApprovalAttestation `json:"attestation"`
		JCSEdgeCases          []struct {
			ID          string          `json:"id"`
			Input       json.RawMessage `json:"input"`
			ExpectedJCS string          `json:"expectedJcs"`
		} `json:"jcsEdgeCases"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "approval-attestation-vector.json"), &doc); err != nil {
		t.Fatalf("unmarshal approval-attestation-vector.json: %v", err)
	}
	if doc.Domain != ApprovalAttestationDomain {
		t.Fatalf("domain mismatch: got %q, want %q", doc.Domain, ApprovalAttestationDomain)
	}
	gotJCS, err := crypto.CanonicalizeValue(doc.Attestation.Payload)
	if err != nil {
		t.Fatalf("CanonicalizeValue payload: %v", err)
	}
	if gotJCS != doc.CanonicalJCSPayload {
		t.Fatalf("canonicalJcsPayload mismatch:\ngot:  %s\nwant: %s", gotJCS, doc.CanonicalJCSPayload)
	}
	signingInput := doc.Domain + gotJCS
	if signingInput != doc.SigningInputUTF8 {
		t.Fatalf("signingInputUtf8 mismatch")
	}
	sum := sha256.Sum256([]byte(signingInput))
	if hex.EncodeToString(sum[:]) != doc.SigningInputSHA256Hex {
		t.Fatalf("signingInputSha256Hex mismatch")
	}
	if err := VerifyApprovalAttestation(doc.Attestation, doc.PublicKeyB64URL); err != nil {
		t.Fatalf("VerifyApprovalAttestation failed: %v", err)
	}
	tampered := doc.Attestation
	tampered.Payload.Decision = "reject"
	if err := VerifyApprovalAttestation(tampered, doc.PublicKeyB64URL); err == nil {
		t.Fatalf("expected tampered attestation to fail verification")
	}
	if len(doc.JCSEdgeCases) != 3 {
		t.Fatalf("expected 3 jcsEdgeCases, got %d", len(doc.JCSEdgeCases))
	}
	for _, tc := range doc.JCSEdgeCases {
		got, err := crypto.CanonicalizeJSON(tc.Input)
		if err != nil {
			t.Fatalf("jcsEdgeCase %s failed: %v", tc.ID, err)
		}
		if got != tc.ExpectedJCS {
			t.Fatalf("jcsEdgeCase %s mismatch:\ngot:  %s\nwant: %s", tc.ID, got, tc.ExpectedJCS)
		}
	}
}

func TestGoldenV02MeshMemoryEvolve(t *testing.T) {
	var doc struct {
		MeshHostSummary           MeshHostSummary `json:"meshHostSummary"`
		AiMemoryFrame             AiMemoryFrame   `json:"aiMemoryFrame"`
		AiMemoryFrameInvalidCases []AiMemoryFrame `json:"aiMemoryFrameInvalidCases"`
		SelfPrRun                 SelfPrRun       `json:"selfPrRun"`
		SelfPrRunInvalidCases     []SelfPrRun     `json:"selfPrRunInvalidCases"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "v02-mesh-memory-evolve.json"), &doc); err != nil {
		t.Fatalf("unmarshal v02-mesh-memory-evolve.json: %v", err)
	}
	if doc.MeshHostSummary.HostID == "" || len(doc.MeshHostSummary.Agents) == 0 {
		t.Fatalf("invalid meshHostSummary")
	}
	if err := ValidateAiMemoryFrame(doc.AiMemoryFrame); err != nil {
		t.Fatalf("valid aiMemoryFrame rejected: %v", err)
	}
	for _, bad := range doc.AiMemoryFrameInvalidCases {
		if err := ValidateAiMemoryFrame(bad); err == nil {
			t.Fatalf("invalid aiMemoryFrame %s unexpectedly accepted", bad.FrameID)
		}
	}
	if err := ValidateSelfPrRun(doc.SelfPrRun); err != nil {
		t.Fatalf("valid selfPrRun rejected: %v", err)
	}
	for _, bad := range doc.SelfPrRunInvalidCases {
		if err := ValidateSelfPrRun(bad); err == nil {
			t.Fatalf("invalid selfPrRun %s unexpectedly accepted", bad.RunID)
		}
	}
}

func TestGoldenV03NoemaFieldCipher(t *testing.T) {
	var doc struct {
		HandshakeInit                NoemaHandshakeInit    `json:"handshakeInit"`
		HandshakeAck                 NoemaHandshakeAck     `json:"handshakeAck"`
		SealedEnvelope               NoemaSealedEnvelope   `json:"sealedEnvelope"`
		SealedEnvelopeAADCanonical   string                `json:"sealedEnvelopeAadCanonical"`
		InvalidLineageEscalationCert LocusLineageCert      `json:"invalidLineageEscalationCert"`
		MitosisUpgradeRun            MitosisUpgradeRun     `json:"mitosisUpgradeRun"`
		MitosisRollbackRun           MitosisUpgradeRun     `json:"mitosisRollbackRun"`
		InvalidMitosisRuns           []MitosisUpgradeRun   `json:"invalidMitosisRuns"`
		InvalidSealedEnvelopes       []NoemaSealedEnvelope `json:"invalidSealedEnvelopes"`
	}
	if err := json.Unmarshal(loadGoldenFile(t, "v03-noema-field-cipher.json"), &doc); err != nil {
		t.Fatalf("unmarshal v03-noema-field-cipher.json: %v", err)
	}
	if doc.HandshakeInit.Protocol != NoemaCipherProtocol || doc.HandshakeAck.Protocol != NoemaCipherProtocol {
		t.Fatalf("unexpected handshake protocol")
	}
	canonicalAAD, digestHex, err := CanonicalizeSealedEnvelopeAAD(doc.SealedEnvelope)
	if err != nil {
		t.Fatalf("CanonicalizeSealedEnvelopeAAD error: %v", err)
	}
	if canonicalAAD != doc.SealedEnvelopeAADCanonical {
		t.Fatalf("sealedEnvelopeAadCanonical mismatch:\ngot:  %s\nwant: %s", canonicalAAD, doc.SealedEnvelopeAADCanonical)
	}
	if digestHex != doc.SealedEnvelope.AADDigestHex {
		t.Fatalf("aadDigestHex mismatch: got %s, want %s", digestHex, doc.SealedEnvelope.AADDigestHex)
	}
	if err := ValidateSealedEnvelope(doc.SealedEnvelope); err != nil {
		t.Fatalf("valid sealedEnvelope rejected: %v", err)
	}
	for _, badEnv := range doc.InvalidSealedEnvelopes {
		if err := ValidateSealedEnvelope(badEnv); err == nil {
			t.Fatalf("invalid sealedEnvelope %s unexpectedly accepted", badEnv.EnvelopeID)
		}
	}
	if len(doc.HandshakeAck.ResponderLineageChain) != 2 {
		t.Fatalf("expected 2 certs in responderLineageChain")
	}
	rootCert := doc.HandshakeAck.ResponderLineageChain[0]
	shadowCert := doc.HandshakeAck.ResponderLineageChain[1]
	if err := ValidateLineageDelegation(shadowCert, rootCert); err != nil {
		t.Fatalf("valid shadow delegation rejected: %v", err)
	}
	if err := ValidateLineageDelegation(doc.InvalidLineageEscalationCert, shadowCert); err == nil {
		t.Fatalf("invalid lineage escalation cert unexpectedly accepted")
	}
	if err := ValidateMitosisUpgradeRun(doc.MitosisUpgradeRun); err != nil {
		t.Fatalf("valid mitosisUpgradeRun rejected: %v", err)
	}
	if err := ValidateMitosisUpgradeRun(doc.MitosisRollbackRun); err != nil {
		t.Fatalf("valid mitosisRollbackRun rejected: %v", err)
	}
	for _, badRun := range doc.InvalidMitosisRuns {
		if err := ValidateMitosisUpgradeRun(badRun); err == nil {
			t.Fatalf("invalid mitosis run %s unexpectedly accepted", badRun.RunID)
		}
	}
}

func TestEventBusAndProjectionSnapshot(t *testing.T) {
	bus := NewEventBus(2)
	id1, ch1 := bus.Subscribe()
	id2, ch2 := bus.Subscribe()
	if bus.SubscriberCount() != 2 {
		t.Fatalf("expected 2 subscribers, got %d", bus.SubscriberCount())
	}

	ev := DaemonStreamEvent{Event: "text_delta", SessionID: "s1", Delta: "hi"}
	del, drop := bus.Publish(ev)
	if del != 2 || drop != 0 {
		t.Fatalf("expected delivered=2 dropped=0, got %d/%d", del, drop)
	}
	_, _ = bus.Publish(ev)
	del, drop = bus.Publish(ev)
	if del != 0 || drop != 2 {
		t.Fatalf("expected non-blocking drop on full buffer, got %d/%d", del, drop)
	}

	got := <-ch1
	if got.Delta != "hi" {
		t.Fatalf("unexpected event: %+v", got)
	}
	bus.Unsubscribe(id1)
	if _, ok := <-ch1; ok {
		for range ch1 {
		}
	}

	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		for i := 0; i < 50; i++ {
			bus.Publish(DaemonStreamEvent{Event: "text_delta", Turn: i})
		}
	}()
	go func() {
		defer wg.Done()
		for range ch2 {
		}
	}()
	bus.Unsubscribe(id2)
	bus.Close()
	wg.Wait()

	snap := BuildProjectionSnapshot(
		HealthResponse{Status: "ok", Channel: ChannelDev, HarnessID: "h1", Version: "0.7.1"},
		[]DaemonStreamEvent{ev},
		time.Date(2026, 6, 1, 12, 0, 0, 0, time.UTC),
	)
	raw, err := snap.ToJSON()
	if err != nil || len(raw) == 0 {
		t.Fatalf("ProjectionSnapshot.ToJSON failed: %v", err)
	}
}
