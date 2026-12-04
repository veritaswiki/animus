package protocol

import (
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

func readGoldenFile(t *testing.T, name string) []byte {
	t.Helper()
	p := filepath.Join("..", "..", "..", "contracts", "golden", name)
	raw, err := os.ReadFile(p)
	if err != nil {
		t.Fatalf("read golden fixture %s: %v", p, err)
	}
	return raw
}

func assertJSONSemanticallyEqual(t *testing.T, label string, wantRaw, gotRaw []byte) {
	t.Helper()
	var want, got any
	if err := json.Unmarshal(wantRaw, &want); err != nil {
		t.Fatalf("%s: unmarshal want JSON: %v", label, err)
	}
	if err := json.Unmarshal(gotRaw, &got); err != nil {
		t.Fatalf("%s: unmarshal got JSON: %v", label, err)
	}
	if !reflect.DeepEqual(want, got) {
		t.Fatalf("%s: JSON round-trip mismatch\nwant: %s\ngot:  %s", label, string(wantRaw), string(gotRaw))
	}
}

func TestGoldenChannelSpecs(t *testing.T) {
	raw := readGoldenFile(t, "channel-specs.json")
	var fixture struct {
		SampleHomeDir string `json:"sampleHomeDir"`
		EnvVars       struct {
			Channel    string `json:"channel"`
			ProfileDir string `json:"profileDir"`
		} `json:"envVars"`
		Channels map[string]struct {
			Channel          string `json:"channel"`
			ProfileDir       string `json:"profile_dir"`
			ConfigFile       string `json:"config_file"`
			GeminiDir        string `json:"gemini_dir"`
			AppDataDir       string `json:"app_data_dir"`
			RunDir           string `json:"run_dir"`
			UDSSocketPath    string `json:"uds_socket_path"`
			MCPUDSSocketPath string `json:"mcp_uds_socket_path"`
			CASDir           string `json:"cas_dir"`
			TracesDir        string `json:"traces_dir"`
			BackupsDir       string `json:"backups_dir"`
			PluginsDir       string `json:"plugins_dir"`
			HTTPPort         int    `json:"http_port"`
			HTTPBindAddr     string `json:"http_bind_addr"`
			MacOSBundleID    string `json:"macos_bundle_id"`
			MacOSAppName     string `json:"macos_app_name"`
			SystemdService   string `json:"systemd_service"`
			LaunchdPlist     string `json:"launchd_plist"`
			DaemonBinaryName string `json:"daemon_binary_name"`
		} `json:"channels"`
		CrossChannelRejectCases []struct {
			Channel             string `json:"channel"`
			CandidateProfileDir string `json:"candidateProfileDir"`
		} `json:"crossChannelRejectCases"`
		InvalidChannelInputs []string `json:"invalidChannelInputs"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatalf("unmarshal channel-specs.json: %v", err)
	}

	if fixture.EnvVars.Channel != channel.EnvChannel || fixture.EnvVars.ProfileDir != channel.EnvProfileDir {
		t.Fatalf("env var mismatch: got (%q, %q), want (%q, %q)",
			channel.EnvChannel, channel.EnvProfileDir, fixture.EnvVars.Channel, fixture.EnvVars.ProfileDir)
	}

	for name, want := range fixture.Channels {
		ch, err := channel.Parse(name)
		if err != nil {
			t.Fatalf("Parse(%q) error: %v", name, err)
		}
		got, err := channel.DeriveSpec(ch, fixture.SampleHomeDir)
		if err != nil {
			t.Fatalf("DeriveSpec(%q) error: %v", name, err)
		}
		checks := []struct {
			field     string
			got, want any
		}{
			{"channel", string(got.Channel), want.Channel},
			{"profile_dir", got.ProfileDir, want.ProfileDir},
			{"config_file", got.ConfigFile, want.ConfigFile},
			{"gemini_dir", got.GeminiDir, want.GeminiDir},
			{"app_data_dir", got.AppDataDir, want.AppDataDir},
			{"run_dir", got.RunDir, want.RunDir},
			{"uds_socket_path", got.UDSSocketPath, want.UDSSocketPath},
			{"mcp_uds_socket_path", got.MCPUDSSocketPath, want.MCPUDSSocketPath},
			{"cas_dir", got.CASDir, want.CASDir},
			{"traces_dir", got.TracesDir, want.TracesDir},
			{"backups_dir", got.BackupsDir, want.BackupsDir},
			{"plugins_dir", got.PluginsDir, want.PluginsDir},
			{"http_port", got.HTTPPort, want.HTTPPort},
			{"http_bind_addr", got.HTTPBindAddr, want.HTTPBindAddr},
			{"macos_bundle_id", got.MacOSBundleID, want.MacOSBundleID},
			{"macos_app_name", got.MacOSAppName, want.MacOSAppName},
			{"systemd_service", got.SystemdService, want.SystemdService},
			{"launchd_plist", got.LaunchdPlist, want.LaunchdPlist},
			{"daemon_binary_name", got.DaemonBinaryName, want.DaemonBinaryName},
		}
		for _, ck := range checks {
			if ck.got != ck.want {
				t.Errorf("channel %s.%s = %v, want %v", name, ck.field, ck.got, ck.want)
			}
		}
	}

	for _, rc := range fixture.CrossChannelRejectCases {
		ch, err := channel.Parse(rc.Channel)
		if err != nil {
			t.Fatalf("Parse(%q): %v", rc.Channel, err)
		}
		if _, err := channel.EnsureIsolated(ch, fixture.SampleHomeDir, rc.CandidateProfileDir); err == nil {
			t.Errorf("EnsureIsolated(%q, %q) expected rejection, got nil", rc.Channel, rc.CandidateProfileDir)
		}
	}

	for _, bad := range fixture.InvalidChannelInputs {
		if _, err := channel.Parse(bad); err == nil {
			t.Errorf("Parse(%q) expected error for invalid channel input", bad)
		}
	}
}

func TestGoldenGenUICards(t *testing.T) {
	raw := readGoldenFile(t, "genui-cards.json")
	var fixture struct {
		CardSchemaAll7   json.RawMessage `json:"cardSchemaAll7"`
		GenUiModes       []GenUiMode     `json:"genUiModes"`
		UiArtifactRef    json.RawMessage `json:"uiArtifactRef"`
		Tier2Constraints struct {
			DefaultMaxInlineHeightPx uint32 `json:"defaultMaxInlineHeightPx"`
			MaxHtmlBytes             int    `json:"maxHtmlBytes"`
			IframeSandbox            string `json:"iframeSandbox"`
			SrcdocCsp                string `json:"srcdocCsp"`
			ForbiddenPatterns        []struct {
				Token  string `json:"token"`
				Reason string `json:"reason"`
			} `json:"forbiddenPatterns"`
		} `json:"tier2Constraints"`
		Tier2InvalidHtmlCases []struct {
			ID            string `json:"id"`
			HTML          string `json:"html"`
			ExpectedToken string `json:"expectedToken"`
		} `json:"tier2InvalidHtmlCases"`
		Tier2ValidWidgets   []json.RawMessage `json:"tier2ValidWidgets"`
		Tier2InvalidWidgets []json.RawMessage `json:"tier2InvalidWidgets"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatalf("unmarshal genui-cards.json: %v", err)
	}

	// 1. All 7 CardBlock variants round-trip.
	var card CardSchema
	if err := json.Unmarshal(fixture.CardSchemaAll7, &card); err != nil {
		t.Fatalf("unmarshal cardSchemaAll7: %v", err)
	}
	if len(card.Blocks) != 7 {
		t.Fatalf("cardSchemaAll7 has %d blocks, want 7", len(card.Blocks))
	}
	wantTypes := []CardBlockType{
		BlockTypeSummary, BlockTypeKpiRow, BlockTypeCompareTable,
		BlockTypeDiffApproval, BlockTypeDagStatus, BlockTypeCodeBlock, BlockTypeActionBar,
	}
	for i, wt := range wantTypes {
		if card.Blocks[i].Type != wt {
			t.Errorf("block[%d].Type = %q, want %q", i, card.Blocks[i].Type, wt)
		}
	}
	reencodedCard, err := json.Marshal(card)
	if err != nil {
		t.Fatalf("marshal cardSchemaAll7: %v", err)
	}
	assertJSONSemanticallyEqual(t, "cardSchemaAll7", fixture.CardSchemaAll7, reencodedCard)

	// 2. GenUiModes exact parity.
	wantModes := []GenUiMode{GenUiModeStrict, GenUiModeCompact, GenUiModePlain}
	if !reflect.DeepEqual(fixture.GenUiModes, wantModes) {
		t.Fatalf("genUiModes = %v, want %v", fixture.GenUiModes, wantModes)
	}

	// 3. UiArtifactRef round-trip.
	var ref UiArtifactRef
	if err := json.Unmarshal(fixture.UiArtifactRef, &ref); err != nil {
		t.Fatalf("unmarshal uiArtifactRef: %v", err)
	}
	reencodedRef, err := json.Marshal(ref)
	if err != nil {
		t.Fatalf("marshal uiArtifactRef: %v", err)
	}
	assertJSONSemanticallyEqual(t, "uiArtifactRef", fixture.UiArtifactRef, reencodedRef)

	// 4. Tier 2 constraints & forbidden patterns parity.
	tc := fixture.Tier2Constraints
	if tc.DefaultMaxInlineHeightPx != DefaultMaxInlineHeightPx ||
		tc.MaxHtmlBytes != MaxTier2HTMLBytes ||
		tc.IframeSandbox != Tier2IframeSandbox ||
		tc.SrcdocCsp != Tier2SrcdocCSP {
		t.Fatalf("Tier 2 constraint constants drifted from golden fixture: %+v", tc)
	}
	if len(tc.ForbiddenPatterns) != len(Tier2ForbiddenPatterns) {
		t.Fatalf("forbiddenPatterns count = %d, want %d", len(Tier2ForbiddenPatterns), len(tc.ForbiddenPatterns))
	}
	for i, fp := range tc.ForbiddenPatterns {
		if Tier2ForbiddenPatterns[i].Token != fp.Token || Tier2ForbiddenPatterns[i].Reason != fp.Reason {
			t.Errorf("forbiddenPatterns[%d] = %+v, want %+v", i, Tier2ForbiddenPatterns[i], fp)
		}
	}

	// 5. Tier 2 HTML negative vectors + size limit.
	for _, c := range fixture.Tier2InvalidHtmlCases {
		if err := ValidateTier2HTML(c.HTML); err == nil {
			t.Errorf("ValidateTier2HTML(%s) expected error for token %q, got nil", c.ID, c.ExpectedToken)
		}
	}
	if err := ValidateTier2HTML(strings.Repeat("a", MaxTier2HTMLBytes+1)); err == nil {
		t.Error("ValidateTier2HTML expected rejection for payload exceeding MaxTier2HTMLBytes")
	}

	// 6. Tier 2 valid and invalid widgets.
	for i, rawW := range fixture.Tier2ValidWidgets {
		var w Tier2Widget
		if err := json.Unmarshal(rawW, &w); err != nil {
			t.Fatalf("unmarshal valid widget[%d]: %v", i, err)
		}
		if err := w.Validate(tc.DefaultMaxInlineHeightPx); err != nil {
			t.Errorf("valid widget[%d] failed Validate: %v", i, err)
		}
	}
	for i, rawW := range fixture.Tier2InvalidWidgets {
		var w Tier2Widget
		if err := json.Unmarshal(rawW, &w); err != nil {
			t.Fatalf("unmarshal invalid widget[%d]: %v", i, err)
		}
		if err := w.Validate(tc.DefaultMaxInlineHeightPx); err == nil {
			t.Errorf("invalid widget[%d] (%s) expected Validate error, got nil", i, w.Title)
		}
	}
}

func TestGoldenA2AV101(t *testing.T) {
	raw := readGoldenFile(t, "a2a-v1.json")
	var fixture struct {
		Constants struct {
			AgentCardWellKnownPath string            `json:"agentCardWellKnownPath"`
			WireVersion            string            `json:"wireVersion"`
			SpecRelease            string            `json:"specRelease"`
			MediaType              string            `json:"mediaType"`
			HeaderVersion          string            `json:"headerVersion"`
			HeaderExtensions       string            `json:"headerExtensions"`
			JSONRPCVersion         string            `json:"jsonRpcVersion"`
			Extensions             map[string]string `json:"extensions"`
			MediaTypes             map[string]string `json:"mediaTypes"`
			Methods                map[string]string `json:"methods"`
			ErrorCodes             map[string]int    `json:"errorCodes"`
		} `json:"constants"`
		Roles                []Role            `json:"roles"`
		TaskStates           []TaskState       `json:"taskStates"`
		Parts                []json.RawMessage `json:"parts"`
		AgentCard            json.RawMessage   `json:"agentCard"`
		SendMessageRequest   json.RawMessage   `json:"sendMessageRequest"`
		SendMessageResponses struct {
			Message json.RawMessage `json:"message"`
			Task    json.RawMessage `json:"task"`
		} `json:"sendMessageResponses"`
		StreamResponses   []json.RawMessage `json:"streamResponses"`
		ApprovalChallenge json.RawMessage   `json:"approvalChallenge"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatalf("unmarshal a2a-v1.json: %v", err)
	}

	c := fixture.Constants
	constChecks := map[string][2]any{
		"agentCardWellKnownPath":      {AgentCardWellKnownPath, c.AgentCardWellKnownPath},
		"wireVersion":                 {A2AWireVersion, c.WireVersion},
		"specRelease":                 {A2ASpecRelease, c.SpecRelease},
		"mediaType":                   {A2AMediaType, c.MediaType},
		"headerVersion":               {A2AHeaderVersion, c.HeaderVersion},
		"headerExtensions":            {A2AHeaderExtensions, c.HeaderExtensions},
		"jsonRpcVersion":              {JSONRPCVersion, c.JSONRPCVersion},
		"ext.genuiV1":                 {ExtGenUIV1, c.Extensions["genuiV1"]},
		"ext.guardedApprovalV1":       {ExtGuardedApproval, c.Extensions["guardedApprovalV1"]},
		"ext.opsControlV1":            {ExtOpsControlV1, c.Extensions["opsControlV1"]},
		"ext.bindingRelayWsV1":        {ExtBindingRelayWSV1, c.Extensions["bindingRelayWsV1"]},
		"media.card":                  {MediaTypeCard, c.MediaTypes["card"]},
		"media.uiTemplate":            {MediaTypeUiTemplate, c.MediaTypes["uiTemplate"]},
		"media.htmlWidgetRef":         {MediaTypeHtmlWidgetRef, c.MediaTypes["htmlWidgetRef"]},
		"media.approvalChallenge":     {MediaTypeApprovalChallenge, c.MediaTypes["approvalChallenge"]},
		"media.approvalDecision":      {MediaTypeApprovalDecision, c.MediaTypes["approvalDecision"]},
		"method.sendMessage":          {MethodSendMessage, c.Methods["sendMessage"]},
		"method.sendStreamingMessage": {MethodSendStreamingMessage, c.Methods["sendStreamingMessage"]},
		"method.getTask":              {MethodGetTask, c.Methods["getTask"]},
		"method.listTasks":            {MethodListTasks, c.Methods["listTasks"]},
		"method.cancelTask":           {MethodCancelTask, c.Methods["cancelTask"]},
		"method.subscribeToTask":      {MethodSubscribeToTask, c.Methods["subscribeToTask"]},
		"method.createPush":           {MethodCreateTaskPushNotificationCfg, c.Methods["createTaskPushNotificationConfig"]},
		"method.getPush":              {MethodGetTaskPushNotificationCfg, c.Methods["getTaskPushNotificationConfig"]},
		"method.listPush":             {MethodListTaskPushNotificationCfgs, c.Methods["listTaskPushNotificationConfigs"]},
		"method.deletePush":           {MethodDeleteTaskPushNotificationCfg, c.Methods["deleteTaskPushNotificationConfig"]},
		"method.getExtendedAgentCard": {MethodGetExtendedAgentCard, c.Methods["getExtendedAgentCard"]},
		"err.jsonParseError":          {ErrCodeJSONParseError, c.ErrorCodes["jsonParseError"]},
		"err.invalidRequest":          {ErrCodeInvalidRequest, c.ErrorCodes["invalidRequest"]},
		"err.methodNotFound":          {ErrCodeMethodNotFound, c.ErrorCodes["methodNotFound"]},
		"err.invalidParams":           {ErrCodeInvalidParams, c.ErrorCodes["invalidParams"]},
		"err.internalError":           {ErrCodeInternalError, c.ErrorCodes["internalError"]},
		"err.taskNotFound":            {ErrCodeTaskNotFound, c.ErrorCodes["taskNotFound"]},
		"err.taskNotCancelable":       {ErrCodeTaskNotCancelable, c.ErrorCodes["taskNotCancelable"]},
		"err.pushNotSupported":        {ErrCodePushNotificationNotSupported, c.ErrorCodes["pushNotificationNotSupported"]},
		"err.unsupportedOperation":    {ErrCodeUnsupportedOperation, c.ErrorCodes["unsupportedOperation"]},
		"err.contentTypeNotSupported": {ErrCodeContentTypeNotSupported, c.ErrorCodes["contentTypeNotSupported"]},
		"err.invalidAgentResponse":    {ErrCodeInvalidAgentResponse, c.ErrorCodes["invalidAgentResponse"]},
		"err.extendedCardNotCfg":      {ErrCodeExtendedAgentCardNotConfigured, c.ErrorCodes["extendedAgentCardNotConfigured"]},
		"err.extensionRequired":       {ErrCodeExtensionSupportRequired, c.ErrorCodes["extensionSupportRequired"]},
		"err.versionNotSupported":     {ErrCodeVersionNotSupported, c.ErrorCodes["versionNotSupported"]},
		"err.harnessOffline":          {ErrCodeHarnessOffline, c.ErrorCodes["harnessOffline"]},
		"err.approvalRequired":        {ErrCodeApprovalRequired, c.ErrorCodes["approvalRequired"]},
	}
	for k, pair := range constChecks {
		if pair[0] != pair[1] {
			t.Errorf("A2A constant %s = %v, want %v", k, pair[0], pair[1])
		}
	}

	wantRoles := []Role{RoleUnspecified, RoleUser, RoleAgent}
	if !reflect.DeepEqual(fixture.Roles, wantRoles) {
		t.Fatalf("roles = %v, want %v", fixture.Roles, wantRoles)
	}
	wantStates := []TaskState{
		TaskStateUnspecified, TaskStateSubmitted, TaskStateWorking,
		TaskStateCompleted, TaskStateFailed, TaskStateCanceled,
		TaskStateInputRequired, TaskStateRejected, TaskStateAuthRequired,
	}
	if !reflect.DeepEqual(fixture.TaskStates, wantStates) {
		t.Fatalf("taskStates = %v, want %v", fixture.TaskStates, wantStates)
	}

	// Flat Parts (zero kind field).
	for i, rawPart := range fixture.Parts {
		var p Part
		if err := json.Unmarshal(rawPart, &p); err != nil {
			t.Fatalf("unmarshal part[%d]: %v", i, err)
		}
		out, err := json.Marshal(p)
		if err != nil {
			t.Fatalf("marshal part[%d]: %v", i, err)
		}
		if strings.Contains(string(out), `"kind"`) {
			t.Errorf("part[%d] must NOT emit legacy kind field: %s", i, out)
		}
		assertJSONSemanticallyEqual(t, "a2a.part", rawPart, out)
	}

	// AgentCard round-trip (including securitySchemes & securityRequirements).
	var card AgentCard
	if err := json.Unmarshal(fixture.AgentCard, &card); err != nil {
		t.Fatalf("unmarshal AgentCard: %v", err)
	}
	if len(card.SecuritySchemes) == 0 || len(card.SecurityRequirements) == 0 {
		t.Fatalf("AgentCard missing securitySchemes or securityRequirements: %+v", card)
	}
	outCard, err := json.Marshal(card)
	if err != nil {
		t.Fatalf("marshal AgentCard: %v", err)
	}
	assertJSONSemanticallyEqual(t, "a2a.agentCard", fixture.AgentCard, outCard)

	// SendMessageRequest + SendMessageResponses round-trip.
	var smReq SendMessageRequest
	if err := json.Unmarshal(fixture.SendMessageRequest, &smReq); err != nil {
		t.Fatalf("unmarshal SendMessageRequest: %v", err)
	}
	outReq, err := json.Marshal(smReq)
	if err != nil {
		t.Fatalf("marshal SendMessageRequest: %v", err)
	}
	assertJSONSemanticallyEqual(t, "a2a.sendMessageRequest", fixture.SendMessageRequest, outReq)

	for label, rawResp := range map[string]json.RawMessage{
		"sendMessageResponses.message": fixture.SendMessageResponses.Message,
		"sendMessageResponses.task":    fixture.SendMessageResponses.Task,
	} {
		var resp SendMessageResponse
		if err := json.Unmarshal(rawResp, &resp); err != nil {
			t.Fatalf("unmarshal %s: %v", label, err)
		}
		out, err := json.Marshal(resp)
		if err != nil {
			t.Fatalf("marshal %s: %v", label, err)
		}
		assertJSONSemanticallyEqual(t, label, rawResp, out)
	}

	// StreamResponse (all 4 outer-key discriminated variants).
	if len(fixture.StreamResponses) != 4 {
		t.Fatalf("expected 4 streamResponses, got %d", len(fixture.StreamResponses))
	}
	for i, rawSR := range fixture.StreamResponses {
		var sr StreamResponse
		if err := json.Unmarshal(rawSR, &sr); err != nil {
			t.Fatalf("unmarshal streamResponses[%d]: %v", i, err)
		}
		out, err := json.Marshal(sr)
		if err != nil {
			t.Fatalf("marshal streamResponses[%d]: %v", i, err)
		}
		if strings.Contains(string(out), `"kind"`) || strings.Contains(string(out), `"final"`) {
			t.Errorf("streamResponses[%d] emitted forbidden legacy v0.3 key: %s", i, out)
		}
		assertJSONSemanticallyEqual(t, "a2a.streamResponse", rawSR, out)
	}

	// ApprovalChallenge round-trip.
	var ch ApprovalChallenge
	if err := json.Unmarshal(fixture.ApprovalChallenge, &ch); err != nil {
		t.Fatalf("unmarshal approvalChallenge: %v", err)
	}
	outCh, err := json.Marshal(ch)
	if err != nil {
		t.Fatalf("marshal approvalChallenge: %v", err)
	}
	assertJSONSemanticallyEqual(t, "a2a.approvalChallenge", fixture.ApprovalChallenge, outCh)
}

func TestGoldenDaemonAPI(t *testing.T) {
	raw := readGoldenFile(t, "daemon-api.json")
	var fixture struct {
		HealthResponse        json.RawMessage   `json:"healthResponse"`
		OpsStatusResponse     json.RawMessage   `json:"opsStatusResponse"`
		RolloverRequest       json.RawMessage   `json:"rolloverRequest"`
		RolloverResponse      json.RawMessage   `json:"rolloverResponse"`
		ApprovalDecideRequest json.RawMessage   `json:"approvalDecideRequest"`
		WidgetActionRequest   json.RawMessage   `json:"widgetActionRequest"`
		WidgetActionResponse  json.RawMessage   `json:"widgetActionResponse"`
		StreamEvents          []json.RawMessage `json:"streamEvents"`
		ThinkingDelta         json.RawMessage   `json:"thinkingDelta"`
		ThinkingSummary       json.RawMessage   `json:"thinkingSummary"`
		ToolActivityGroup     json.RawMessage   `json:"toolActivityGroup"`
		UiPreferences         json.RawMessage   `json:"uiPreferences"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatalf("unmarshal daemon-api.json: %v", err)
	}

	roundtrip := func(name string, in json.RawMessage, target any) []byte {
		if err := json.Unmarshal(in, target); err != nil {
			t.Fatalf("unmarshal %s: %v", name, err)
		}
		out, err := json.Marshal(target)
		if err != nil {
			t.Fatalf("marshal %s: %v", name, err)
		}
		assertJSONSemanticallyEqual(t, name, in, out)
		return out
	}

	var health HealthResponse
	roundtrip("healthResponse", fixture.HealthResponse, &health)

	var ops OpsStatusResponse
	roundtrip("opsStatusResponse", fixture.OpsStatusResponse, &ops)

	var rollReq RolloverRequest
	roundtrip("rolloverRequest", fixture.RolloverRequest, &rollReq)

	var rollResp RolloverResponse
	roundtrip("rolloverResponse", fixture.RolloverResponse, &rollResp)

	var decideReq ApprovalDecideRequest
	outDecide := roundtrip("approvalDecideRequest", fixture.ApprovalDecideRequest, &decideReq)
	if decideReq.Attestation == nil || decideReq.Nonce != "nonce-golden-001" {
		t.Fatalf("approvalDecideRequest missing nonce or attestation: %s", outDecide)
	}

	var widgetReq WidgetActionRequest
	outWidgetReq := roundtrip("widgetActionRequest", fixture.WidgetActionRequest, &widgetReq)
	if strings.Contains(string(outWidgetReq), `"artifact_id"`) || !strings.Contains(string(outWidgetReq), `"actionId"`) {
		t.Fatalf("widgetActionRequest must use actionId and never artifact_id: %s", outWidgetReq)
	}

	var widgetResp WidgetActionResponse
	roundtrip("widgetActionResponse", fixture.WidgetActionResponse, &widgetResp)

	// All 12 DaemonStreamEvent variants.
	if len(fixture.StreamEvents) != 12 {
		t.Fatalf("expected 12 streamEvents in daemon-api.json, got %d", len(fixture.StreamEvents))
	}
	seenEvents := map[DaemonStreamEventType]bool{}
	for i, evRaw := range fixture.StreamEvents {
		var ev DaemonStreamEvent
		if err := json.Unmarshal(evRaw, &ev); err != nil {
			t.Fatalf("unmarshal streamEvents[%d]: %v", i, err)
		}
		if ev.Event == "" {
			t.Fatalf("streamEvents[%d] decoded empty event discriminator", i)
		}
		seenEvents[ev.Event] = true
		out, err := json.Marshal(ev)
		if err != nil {
			t.Fatalf("marshal streamEvents[%d] (%s): %v", i, ev.Event, err)
		}
		assertJSONSemanticallyEqual(t, "streamEvent."+string(ev.Event), evRaw, out)
	}
	all12 := []DaemonStreamEventType{
		EventSessionStarted, EventTextDelta, EventToolCallStarted, EventToolCallCompleted,
		EventGenUiCard, EventGenUiWidget, EventContextMeterUpdated, EventApprovalRequested,
		EventUnitReworkIssued, EventDagNodeUpdated, EventSessionRollover, EventError,
	}
	for _, wantEv := range all12 {
		if !seenEvents[wantEv] {
			t.Errorf("daemon-api.json missing stream event %q", wantEv)
		}
	}

	// v0.3.0 structured thinking/tool stream events & UI preferences contracts.
	var thinkingDelta DaemonStreamEvent
	roundtrip("thinkingDelta", fixture.ThinkingDelta, &thinkingDelta)
	if thinkingDelta.Event != EventThinkingDelta || thinkingDelta.TurnID != "sess-golden-001:turn-1" ||
		thinkingDelta.PhaseLabel == nil || thinkingDelta.ElapsedMs == nil || *thinkingDelta.ElapsedMs != 180 {
		t.Fatalf("unexpected thinkingDelta decoded: %+v", thinkingDelta)
	}

	var thinkingSummary DaemonStreamEvent
	roundtrip("thinkingSummary", fixture.ThinkingSummary, &thinkingSummary)
	if thinkingSummary.Event != EventThinkingSummary || thinkingSummary.DurationMs == nil || *thinkingSummary.DurationMs != 920 ||
		thinkingSummary.FullTextLen == nil || *thinkingSummary.FullTextLen != 384 || thinkingSummary.Summary == nil {
		t.Fatalf("unexpected thinkingSummary decoded: %+v", thinkingSummary)
	}

	var toolGroup DaemonStreamEvent
	roundtrip("toolActivityGroup", fixture.ToolActivityGroup, &toolGroup)
	if toolGroup.Event != EventToolActivityGroup || toolGroup.GroupID != "grp-golden-001" ||
		len(toolGroup.Steps) != 2 || toolGroup.CompletedCount == nil || *toolGroup.CompletedCount != 2 ||
		toolGroup.TotalCount == nil || *toolGroup.TotalCount != 2 || toolGroup.Steps[1].ExitCode == nil || *toolGroup.Steps[1].ExitCode != 0 {
		t.Fatalf("unexpected toolActivityGroup decoded: %+v", toolGroup)
	}

	var uiPrefs UiPreferences
	roundtrip("uiPreferences", fixture.UiPreferences, &uiPrefs)
	if uiPrefs.Language != UiLanguageZhCN || uiPrefs.Theme != UiThemeDark ||
		uiPrefs.ThinkingDisplay != ThinkingDisplayAutoCollapse || !uiPrefs.InspectorVisible {
		t.Fatalf("unexpected uiPreferences decoded: %+v", uiPrefs)
	}

	// Empty JSON object must decode canonical defaults (including inspectorVisible=true).
	var emptyPrefs UiPreferences
	if err := json.Unmarshal([]byte(`{}`), &emptyPrefs); err != nil {
		t.Fatalf("unmarshal empty UiPreferences: %v", err)
	}
	if !reflect.DeepEqual(emptyPrefs, DefaultUiPreferences()) {
		t.Fatalf("empty UiPreferences = %+v, want default %+v", emptyPrefs, DefaultUiPreferences())
	}

	// Partial UiPreferencesPatch preserves untouched fields.
	emptyPrefs.ApplyPatch(UiPreferencesPatch{
		Language:         Ptr(UiLanguageZhCN),
		ThinkingDisplay:  Ptr(ThinkingDisplayAlwaysExpand),
		InspectorVisible: Ptr(false),
	}, "2026-06-01T12:10:00.000Z")
	if emptyPrefs.Language != UiLanguageZhCN || emptyPrefs.ThinkingDisplay != ThinkingDisplayAlwaysExpand ||
		emptyPrefs.Theme != UiThemeSystem || emptyPrefs.InspectorVisible || emptyPrefs.UpdatedAt == nil {
		t.Fatalf("unexpected patched UiPreferences: %+v", emptyPrefs)
	}
}

func TestGoldenApprovalAttestationEd25519AndJCS(t *testing.T) {
	raw := readGoldenFile(t, "approval-attestation-vector.json")
	var vec struct {
		Alg                 string                 `json:"alg"`
		Domain              string                 `json:"domain"`
		DiffContent         string                 `json:"diffContent"`
		DiffSHA256          string                 `json:"diffSha256"`
		TestSeedB64URL      string                 `json:"testSeedB64Url"`
		PublicKeyB64URL     string                 `json:"publicKeyB64Url"`
		SignatureB64URL     string                 `json:"signatureB64Url"`
		CanonicalJCSPayload string                 `json:"canonicalJcsPayload"`
		SigningInputUTF8    string                 `json:"signingInputUtf8"`
		SigningInputSHA256  string                 `json:"signingInputSha256Hex"`
		Attestation         HubApprovalAttestation `json:"attestation"`
		JCSEdgeCases        []struct {
			ID          string          `json:"id"`
			Input       json.RawMessage `json:"input"`
			ExpectedJCS string          `json:"expectedJcs"`
		} `json:"jcsEdgeCases"`
	}
	if err := json.Unmarshal(raw, &vec); err != nil {
		t.Fatalf("unmarshal approval-attestation-vector.json: %v", err)
	}

	// 1. Canonical domain & SHA-256 parity.
	if vec.Domain != ApprovalAttestationDomain {
		t.Fatalf("domain = %q, want %q", ApprovalAttestationDomain, vec.Domain)
	}
	if gotDiffSHA := SHA256Hex([]byte(vec.DiffContent)); gotDiffSHA != vec.DiffSHA256 {
		t.Fatalf("diffSha256 = %q, want %q", gotDiffSHA, vec.DiffSHA256)
	}

	// 2. Byte-for-byte RFC 8785 JCS + .000Z timestamp + domain-separated transcript parity.
	gotJCS, err := vec.Attestation.CanonicalJCSPayload()
	if err != nil {
		t.Fatalf("CanonicalJCSPayload: %v", err)
	}
	if gotJCS != vec.CanonicalJCSPayload {
		t.Fatalf("CanonicalJCSPayload mismatch:\ngot:  %s\nwant: %s", gotJCS, vec.CanonicalJCSPayload)
	}

	gotTranscript, err := vec.Attestation.CanonicalSigningBytes()
	if err != nil {
		t.Fatalf("CanonicalSigningBytes: %v", err)
	}
	if string(gotTranscript) != vec.SigningInputUTF8 {
		t.Fatalf("signing transcript mismatch:\ngot:  %q\nwant: %q", string(gotTranscript), vec.SigningInputUTF8)
	}
	if gotTranscriptSHA := SHA256Hex(gotTranscript); gotTranscriptSHA != vec.SigningInputSHA256 {
		t.Fatalf("signingInputSha256Hex = %q, want %q", gotTranscriptSHA, vec.SigningInputSHA256)
	}

	// 3. Deterministic Ed25519 key derivation, signing, and verification using Go stdlib crypto/ed25519.
	seed, err := base64.RawURLEncoding.DecodeString(vec.TestSeedB64URL)
	if err != nil {
		t.Fatalf("decode testSeedB64Url: %v", err)
	}
	priv := ed25519.NewKeyFromSeed(seed)
	pub := priv.Public().(ed25519.PublicKey)
	if gotPubB64 := base64.RawURLEncoding.EncodeToString(pub); gotPubB64 != vec.PublicKeyB64URL {
		t.Fatalf("derived publicKeyB64Url = %q, want %q", gotPubB64, vec.PublicKeyB64URL)
	}
	gotSig := ed25519.Sign(priv, gotTranscript)
	if gotSigB64 := base64.RawURLEncoding.EncodeToString(gotSig); gotSigB64 != vec.SignatureB64URL {
		t.Fatalf("Ed25519 signature mismatch:\ngot:  %q\nwant: %q", gotSigB64, vec.SignatureB64URL)
	}
	if err := VerifyApprovalAttestation(vec.Attestation, vec.PublicKeyB64URL); err != nil {
		t.Fatalf("VerifyApprovalAttestation valid vector failed: %v", err)
	}

	// 4. Fail-closed verification negative cases.
	tamperedDecision := vec.Attestation
	tamperedDecision.Payload.Decision = "reject"
	if err := VerifyApprovalAttestation(tamperedDecision, vec.PublicKeyB64URL); err == nil {
		t.Fatal("expected VerifyApprovalAttestation to reject tampered decision")
	}

	tamperedAlg := vec.Attestation
	tamperedAlg.Alg = "ES256"
	if err := VerifyApprovalAttestation(tamperedAlg, vec.PublicKeyB64URL); err == nil {
		t.Fatal("expected VerifyApprovalAttestation to reject non-EdDSA algorithm")
	}

	tamperedSig := vec.Attestation
	badSig := append([]byte(nil), gotSig...)
	badSig[0] ^= 0x01
	tamperedSig.Signature = base64.RawURLEncoding.EncodeToString(badSig)
	if err := VerifyApprovalAttestation(tamperedSig, vec.PublicKeyB64URL); err == nil {
		t.Fatal("expected VerifyApprovalAttestation to reject corrupted signature")
	}

	// 5. RFC 8785 JCS edge cases (nested key sort, -0.0 -> 0, UTF-16 code unit ordering).
	for _, tc := range vec.JCSEdgeCases {
		got, err := CanonicalizeJSONJCS(tc.Input)
		if err != nil {
			t.Fatalf("JCS edge case %s failed: %v", tc.ID, err)
		}
		if got != tc.ExpectedJCS {
			t.Errorf("JCS edge case %s:\ngot:  %s\nwant: %s", tc.ID, got, tc.ExpectedJCS)
		}
	}
}

func TestGoldenV02MeshMemoryEvolve(t *testing.T) {
	raw := readGoldenFile(t, "v02-mesh-memory-evolve.json")
	var fixture struct {
		SchemaVersion string `json:"schemaVersion"`
		AcpProviders  []struct {
			Provider              AcpProviderKind         `json:"provider"`
			WireName              string                  `json:"wireName"`
			ForbidCustomAgentFlag bool                    `json:"forbidCustomAgentFlag"`
			DefaultCapabilities   AcpProviderCapabilities `json:"defaultCapabilities"`
		} `json:"acpProviders"`
		MeshControlActions        []MeshControlAction `json:"meshControlActions"`
		MeshHostSummary           json.RawMessage     `json:"meshHostSummary"`
		MeshHostsResponse         json.RawMessage     `json:"meshHostsResponse"`
		MeshAgentsResponse        json.RawMessage     `json:"meshAgentsResponse"`
		MeshDispatchRequest       json.RawMessage     `json:"meshDispatchRequest"`
		MeshSessionControlRequest json.RawMessage     `json:"meshSessionControlRequest"`
		MeshDispatchResponse      json.RawMessage     `json:"meshDispatchResponse"`
		HotReloadRequest          json.RawMessage     `json:"hotReloadRequest"`
		HotReloadReport           json.RawMessage     `json:"hotReloadReport"`
		AiMemoryFrame             json.RawMessage     `json:"aiMemoryFrame"`
		AiMemoryFrameInvalidCases []json.RawMessage   `json:"aiMemoryFrameInvalidCases"`
		CausalMemoryEdge          json.RawMessage     `json:"causalMemoryEdge"`
		SkillIndexEntry           json.RawMessage     `json:"skillIndexEntry"`
		MemoryGraphResponse       json.RawMessage     `json:"memoryGraphResponse"`
		MemoryDecayRequest        json.RawMessage     `json:"memoryDecayRequest"`
		MemoryDecayReport         json.RawMessage     `json:"memoryDecayReport"`
		SelfImproveRequest        json.RawMessage     `json:"selfImproveRequest"`
		SelfPrRun                 json.RawMessage     `json:"selfPrRun"`
		SelfPrRunInvalidCases     []json.RawMessage   `json:"selfPrRunInvalidCases"`
		SelfImproveResponse       json.RawMessage     `json:"selfImproveResponse"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatalf("unmarshal v02-mesh-memory-evolve.json: %v", err)
	}

	// 1. All 6 AcpProviderKind descriptors & Antigravity guardrail.
	allProviders := AllAcpProviders()
	if len(fixture.AcpProviders) != len(allProviders) {
		t.Fatalf("acpProviders count = %d, want %d", len(fixture.AcpProviders), len(allProviders))
	}
	for i, entry := range fixture.AcpProviders {
		if entry.Provider != allProviders[i] || string(entry.Provider) != entry.WireName {
			t.Errorf("acpProviders[%d] mismatch: got (%q, %q), want %q", i, entry.Provider, entry.WireName, allProviders[i])
		}
		if entry.Provider.ForbidCustomAgentFlag() != entry.ForbidCustomAgentFlag {
			t.Errorf("provider %q ForbidCustomAgentFlag = %v, want %v", entry.Provider, entry.Provider.ForbidCustomAgentFlag(), entry.ForbidCustomAgentFlag)
		}
		if entry.Provider.DefaultCapabilities() != entry.DefaultCapabilities {
			t.Errorf("provider %q DefaultCapabilities = %+v, want %+v", entry.Provider, entry.Provider.DefaultCapabilities(), entry.DefaultCapabilities)
		}
	}
	if !AcpProviderAntigravity.ForbidCustomAgentFlag() {
		t.Fatal("antigravity must unconditionally forbid custom agent flags")
	}

	// 2. All 6 MeshControlAction verbs.
	if !reflect.DeepEqual(fixture.MeshControlActions, AllMeshControlActions()) {
		t.Fatalf("meshControlActions = %v, want %v", fixture.MeshControlActions, AllMeshControlActions())
	}

	roundtrip := func(name string, in json.RawMessage, target any) {
		t.Helper()
		if err := json.Unmarshal(in, target); err != nil {
			t.Fatalf("unmarshal %s: %v", name, err)
		}
		out, err := json.Marshal(target)
		if err != nil {
			t.Fatalf("marshal %s: %v", name, err)
		}
		assertJSONSemanticallyEqual(t, name, in, out)
	}

	// 3. Mesh & HotReload DTO round-trips.
	var hostSummary MeshHostSummary
	roundtrip("meshHostSummary", fixture.MeshHostSummary, &hostSummary)

	var hostsResp MeshHostsResponse
	roundtrip("meshHostsResponse", fixture.MeshHostsResponse, &hostsResp)

	var agentsResp MeshAgentsResponse
	roundtrip("meshAgentsResponse", fixture.MeshAgentsResponse, &agentsResp)

	var dispatchReq MeshDispatchRequest
	roundtrip("meshDispatchRequest", fixture.MeshDispatchRequest, &dispatchReq)

	var sessionCtrlReq MeshSessionControlRequest
	roundtrip("meshSessionControlRequest", fixture.MeshSessionControlRequest, &sessionCtrlReq)

	var dispatchResp MeshDispatchResponse
	roundtrip("meshDispatchResponse", fixture.MeshDispatchResponse, &dispatchResp)
	if len(dispatchResp.GenUiCards) != 1 || len(dispatchResp.GenUiCards[0].Blocks) != 1 {
		t.Fatalf("expected 1 Tier 1 GenUiCard in meshDispatchResponse, got %+v", dispatchResp.GenUiCards)
	}

	var hotReloadReq HotReloadRequest
	roundtrip("hotReloadRequest", fixture.HotReloadRequest, &hotReloadReq)

	var hotReloadReport HotReloadReport
	roundtrip("hotReloadReport", fixture.HotReloadReport, &hotReloadReport)

	// 4. AI Memory DTO round-trips + budget/prefix-hash invariant verification.
	var frame AiMemoryFrame
	roundtrip("aiMemoryFrame", fixture.AiMemoryFrame, &frame)
	if !frame.ValidateBudget() {
		t.Fatalf("valid golden AiMemoryFrame failed ValidateBudget(): %+v", frame)
	}
	if gotHash := frame.ComputeStablePrefixHash(); gotHash != frame.PrefixHash {
		t.Fatalf("ComputeStablePrefixHash() = %q, want %q", gotHash, frame.PrefixHash)
	}
	if len(fixture.AiMemoryFrameInvalidCases) != 2 {
		t.Fatalf("expected 2 invalid AiMemoryFrame cases, got %d", len(fixture.AiMemoryFrameInvalidCases))
	}
	for i, rawBad := range fixture.AiMemoryFrameInvalidCases {
		var bad AiMemoryFrame
		if err := json.Unmarshal(rawBad, &bad); err != nil {
			t.Fatalf("unmarshal aiMemoryFrameInvalidCases[%d]: %v", i, err)
		}
		if bad.ValidateBudget() {
			t.Errorf("invalid AiMemoryFrame %q unexpectedly passed ValidateBudget()", bad.FrameID)
		}
	}

	var edge CausalMemoryEdge
	roundtrip("causalMemoryEdge", fixture.CausalMemoryEdge, &edge)
	if !edge.IsEligibleForFederatedPromotion() {
		t.Fatal("attributed golden CausalMemoryEdge must be eligible for federated promotion")
	}

	var skill SkillIndexEntry
	roundtrip("skillIndexEntry", fixture.SkillIndexEntry, &skill)

	var graph MemoryGraphResponse
	roundtrip("memoryGraphResponse", fixture.MemoryGraphResponse, &graph)

	var decayReq MemoryDecayRequest
	roundtrip("memoryDecayRequest", fixture.MemoryDecayRequest, &decayReq)

	var decayReport MemoryDecayReport
	roundtrip("memoryDecayReport", fixture.MemoryDecayReport, &decayReport)

	// 5. Self-Improve & Self-PR DTO round-trips + 4-layer gate verification.
	var improveReq SelfImproveRequest
	roundtrip("selfImproveRequest", fixture.SelfImproveRequest, &improveReq)
	if !improveReq.DryRun || improveReq.AutoOpenPR {
		t.Fatalf("golden selfImproveRequest must default to fail-safe dryRun=true autoOpenPr=false: %+v", improveReq)
	}

	var run SelfPrRun
	roundtrip("selfPrRun", fixture.SelfPrRun, &run)
	if !run.AllGatesPassed() {
		t.Fatalf("valid golden SelfPrRun failed AllGatesPassed(): %+v", run)
	}
	if len(fixture.SelfPrRunInvalidCases) != 3 {
		t.Fatalf("expected 3 invalid SelfPrRun cases, got %d", len(fixture.SelfPrRunInvalidCases))
	}
	for i, rawBad := range fixture.SelfPrRunInvalidCases {
		var bad SelfPrRun
		if err := json.Unmarshal(rawBad, &bad); err != nil {
			t.Fatalf("unmarshal selfPrRunInvalidCases[%d]: %v", i, err)
		}
		if bad.AllGatesPassed() {
			t.Errorf("invalid SelfPrRun %q unexpectedly passed AllGatesPassed()", bad.RunID)
		}
	}

	var improveResp SelfImproveResponse
	roundtrip("selfImproveResponse", fixture.SelfImproveResponse, &improveResp)
}

func TestGoldenV03NoemaFieldCipher(t *testing.T) {
	raw := readGoldenFile(t, "v03-noema-field-cipher.json")
	var fixture struct {
		SchemaVersion string `json:"schemaVersion"`
		Constants     struct {
			CipherProtocol         string `json:"cipherProtocol"`
			EntitySpecies          string `json:"entitySpecies"`
			LineageCertDomain      string `json:"lineageCertDomain"`
			HandshakeInitDomain    string `json:"handshakeInitDomain"`
			HandshakeAckDomain     string `json:"handshakeAckDomain"`
			SovereigntyLeaseDomain string `json:"sovereigntyLeaseDomain"`
			EnvelopeAADDomain      string `json:"envelopeAadDomain"`
			AEADNonceBytes         int    `json:"aeadNonceBytes"`
		} `json:"constants"`
		LocusRoles        []LocusRole    `json:"locusRoles"`
		MitosisStages     []MitosisStage `json:"mitosisStages"`
		CapabilityPresets struct {
			SovereignFull LocusCapabilityMask `json:"sovereignFull"`
			ShadowStandby LocusCapabilityMask `json:"shadowStandby"`
		} `json:"capabilityPresets"`
		LineageCertChain             []json.RawMessage `json:"lineageCertChain"`
		InvalidLineageEscalationCert json.RawMessage   `json:"invalidLineageEscalationCert"`
		HandshakeInit                json.RawMessage   `json:"handshakeInit"`
		HandshakeAck                 json.RawMessage   `json:"handshakeAck"`
		SealedEnvelope               json.RawMessage   `json:"sealedEnvelope"`
		SealedEnvelopeAADCanonical   string            `json:"sealedEnvelopeAadCanonical"`
		InvalidSealedEnvelopes       []json.RawMessage `json:"invalidSealedEnvelopes"`
		EnvelopeAck                  json.RawMessage   `json:"envelopeAck"`
		SovereigntyLeases            struct {
			ShadowActing     json.RawMessage `json:"shadowActing"`
			PrimaryReclaimed json.RawMessage `json:"primaryReclaimed"`
		} `json:"sovereigntyLeases"`
		MitosisUpgradeRequest json.RawMessage   `json:"mitosisUpgradeRequest"`
		MitosisUpgradeRun     json.RawMessage   `json:"mitosisUpgradeRun"`
		MitosisRollbackRun    json.RawMessage   `json:"mitosisRollbackRun"`
		InvalidMitosisRuns    []json.RawMessage `json:"invalidMitosisRuns"`
		LocusSpawnRequest     json.RawMessage   `json:"locusSpawnRequest"`
		LocusSpawnResponse    json.RawMessage   `json:"locusSpawnResponse"`
		LocusPromoteRequest   json.RawMessage   `json:"locusPromoteRequest"`
		LocusPromoteResponse  json.RawMessage   `json:"locusPromoteResponse"`
		LocusRetireRequest    json.RawMessage   `json:"locusRetireRequest"`
		LocusRetireResponse   json.RawMessage   `json:"locusRetireResponse"`
		NoemaTopologyResponse json.RawMessage   `json:"noemaTopologyResponse"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil {
		t.Fatalf("unmarshal v03-noema-field-cipher.json: %v", err)
	}

	// 1. Canonical constants parity.
	c := fixture.Constants
	constChecks := map[string][2]any{
		"cipherProtocol":         {AnimusCipherProtocol, c.CipherProtocol},
		"cipherProtocolAlias":    {NoemaCipherProtocol, AnimusCipherProtocol},
		"entitySpecies":          {AnimusEntitySpecies, c.EntitySpecies},
		"entitySpeciesAlias":     {NoemaEntitySpecies, AnimusEntitySpecies},
		"entitySpeciesAnimus":    {AnimusEntitySpecies, "Animus"},
		"lineageCertDomain":      {NoemaLineageCertDomain, c.LineageCertDomain},
		"handshakeInitDomain":    {NoemaHandshakeInitDomain, c.HandshakeInitDomain},
		"handshakeAckDomain":     {NoemaHandshakeAckDomain, c.HandshakeAckDomain},
		"sovereigntyLeaseDomain": {NoemaSovereigntyLeaseDomain, c.SovereigntyLeaseDomain},
		"envelopeAadDomain":      {NoemaEnvelopeAADDomain, c.EnvelopeAADDomain},
		"aeadNonceBytes":         {NoemaAEADNonceBytes, c.AEADNonceBytes},
	}
	for k, pair := range constChecks {
		if pair[0] != pair[1] {
			t.Errorf("NOEMA constant %s = %v, want %v", k, pair[0], pair[1])
		}
	}

	// 2. All 7 LocusRole variants & 10 MitosisStage variants.
	if !reflect.DeepEqual(fixture.LocusRoles, AllLocusRoles()) {
		t.Fatalf("locusRoles = %v, want %v", fixture.LocusRoles, AllLocusRoles())
	}
	for _, role := range fixture.LocusRoles {
		parsed, err := ParseLocusRole(string(role))
		if err != nil || parsed != role {
			t.Errorf("ParseLocusRole(%q) = (%q, %v), want %q", role, parsed, err, role)
		}
	}
	if _, err := ParseLocusRole("master"); err == nil {
		t.Error("ParseLocusRole(\"master\") expected error, got nil")
	}
	if !reflect.DeepEqual(fixture.MitosisStages, AllMitosisStages()) {
		t.Fatalf("mitosisStages = %v, want %v", fixture.MitosisStages, AllMitosisStages())
	}

	// 3. Capability presets & monotonic non-amplification invariants.
	if fixture.CapabilityPresets.SovereignFull != SovereignFullCapabilities() {
		t.Fatalf("sovereignFull preset mismatch: %+v", fixture.CapabilityPresets.SovereignFull)
	}
	if fixture.CapabilityPresets.ShadowStandby != ShadowStandbyCapabilities() {
		t.Fatalf("shadowStandby preset mismatch: %+v", fixture.CapabilityPresets.ShadowStandby)
	}
	if !ShadowStandbyCapabilities().IsSubsetOf(SovereignFullCapabilities()) {
		t.Fatal("shadowStandby must be subset of sovereignFull")
	}
	if SovereignFullCapabilities().IsSubsetOf(ShadowStandbyCapabilities()) {
		t.Fatal("sovereignFull must NOT be subset of shadowStandby")
	}

	roundtrip := func(name string, in json.RawMessage, target any) {
		t.Helper()
		if err := json.Unmarshal(in, target); err != nil {
			t.Fatalf("unmarshal %s: %v", name, err)
		}
		out, err := json.Marshal(target)
		if err != nil {
			t.Fatalf("marshal %s: %v", name, err)
		}
		assertJSONSemanticallyEqual(t, name, in, out)
	}

	// 4. Lineage cert chain round-trip, monotonic attenuation, and Ed25519 signature verification.
	if len(fixture.LineageCertChain) != 3 {
		t.Fatalf("lineageCertChain len = %d, want 3", len(fixture.LineageCertChain))
	}
	certs := make([]LocusLineageCert, len(fixture.LineageCertChain))
	for i, rawCert := range fixture.LineageCertChain {
		roundtrip("lineageCertChain", rawCert, &certs[i])
	}
	if err := certs[1].ValidateDelegationFrom(certs[0]); err != nil {
		t.Fatalf("shadow cert delegation from root failed: %v", err)
	}
	if err := certs[2].ValidateDelegationFrom(certs[0]); err != nil {
		t.Fatalf("fork cert delegation from root failed: %v", err)
	}
	for _, cert := range certs {
		if err := cert.VerifySignature(certs[0].Ed25519PublicKeyB64); err != nil {
			t.Fatalf("lineage cert %q Ed25519 signature verification failed: %v", cert.CertID, err)
		}
	}

	var escalatedCert LocusLineageCert
	roundtrip("invalidLineageEscalationCert", fixture.InvalidLineageEscalationCert, &escalatedCert)
	if escalatedCert.Capabilities.IsSubsetOf(certs[1].Capabilities) {
		t.Fatal("escalated child cert must NOT pass IsSubsetOf against shadow parent")
	}
	if err := escalatedCert.ValidateDelegationFrom(certs[1]); err == nil {
		t.Fatal("escalated child cert must fail ValidateDelegationFrom against shadow parent")
	}

	// 5. Mutual NSRP Handshake Init & Ack round-trip, header validation & Ed25519 verification.
	var hsInit NoemaHandshakeInit
	roundtrip("handshakeInit", fixture.HandshakeInit, &hsInit)
	if err := hsInit.ValidateHeader(); err != nil {
		t.Fatalf("handshakeInit.ValidateHeader(): %v", err)
	}
	if hsInit.HybridPqKemSlot == nil || *hsInit.HybridPqKemSlot == "" {
		t.Fatal("handshakeInit expected reserved hybridPqKemSlot")
	}
	if err := hsInit.VerifySignature(certs[0].Ed25519PublicKeyB64); err != nil {
		t.Fatalf("handshakeInit.VerifySignature(): %v", err)
	}

	var hsAck NoemaHandshakeAck
	roundtrip("handshakeAck", fixture.HandshakeAck, &hsAck)
	if err := hsAck.ValidateHeader(); err != nil {
		t.Fatalf("handshakeAck.ValidateHeader(): %v", err)
	}
	if err := hsAck.VerifySignature(certs[1].Ed25519PublicKeyB64); err != nil {
		t.Fatalf("handshakeAck.VerifySignature(): %v", err)
	}

	// 6. Relay-blind NoemaSealedEnvelope round-trip, AAD canonical parity, header validation & negative vectors.
	var sealed NoemaSealedEnvelope
	roundtrip("sealedEnvelope", fixture.SealedEnvelope, &sealed)
	if err := sealed.ValidateHeader(); err != nil {
		t.Fatalf("sealedEnvelope.ValidateHeader(): %v", err)
	}
	gotAAD, err := sealed.ComputeAADCanonical()
	if err != nil {
		t.Fatalf("ComputeAADCanonical: %v", err)
	}
	if gotAAD != fixture.SealedEnvelopeAADCanonical {
		t.Fatalf("ComputeAADCanonical mismatch:\ngot:  %s\nwant: %s", gotAAD, fixture.SealedEnvelopeAADCanonical)
	}
	gotAADDigest, err := sealed.ComputeAADDigestHex()
	if err != nil {
		t.Fatalf("ComputeAADDigestHex: %v", err)
	}
	if gotAADDigest != sealed.AADDigestHex {
		t.Fatalf("ComputeAADDigestHex = %q, want %q", gotAADDigest, sealed.AADDigestHex)
	}
	if len(fixture.InvalidSealedEnvelopes) != 3 {
		t.Fatalf("expected 3 invalidSealedEnvelopes, got %d", len(fixture.InvalidSealedEnvelopes))
	}
	for i, rawBad := range fixture.InvalidSealedEnvelopes {
		var bad NoemaSealedEnvelope
		if err := json.Unmarshal(rawBad, &bad); err != nil {
			t.Fatalf("unmarshal invalidSealedEnvelopes[%d]: %v", i, err)
		}
		if err := bad.ValidateHeader(); err == nil {
			t.Errorf("invalidSealedEnvelopes[%d] (%s) unexpectedly passed ValidateHeader()", i, bad.EnvelopeID)
		}
	}

	var envAck NoemaEnvelopeAck
	roundtrip("envelopeAck", fixture.EnvelopeAck, &envAck)
	if !envAck.Accepted || !envAck.RelayBlind {
		t.Fatalf("envelopeAck expected accepted=true relayBlind=true, got %+v", envAck)
	}

	// 7. Monotonic Fencing Epoch SovereigntyLease supersession & Ed25519 signatures.
	var shadowLease, reclaimedLease SovereigntyLease
	roundtrip("sovereigntyLeases.shadowActing", fixture.SovereigntyLeases.ShadowActing, &shadowLease)
	roundtrip("sovereigntyLeases.primaryReclaimed", fixture.SovereigntyLeases.PrimaryReclaimed, &reclaimedLease)
	if !reclaimedLease.Supersedes(shadowLease) || shadowLease.Supersedes(reclaimedLease) {
		t.Fatalf("unexpected SovereigntyLease supersession: shadow=%d reclaimed=%d", shadowLease.FencingEpoch, reclaimedLease.FencingEpoch)
	}
	if err := shadowLease.VerifySignature(certs[0].Ed25519PublicKeyB64); err != nil {
		t.Fatalf("shadowLease.VerifySignature(): %v", err)
	}
	if err := reclaimedLease.VerifySignature(certs[1].Ed25519PublicKeyB64); err != nil {
		t.Fatalf("reclaimedLease.VerifySignature(): %v", err)
	}

	// 8. Living Mitosis zero-downtime invariants (positive & negative).
	var mitosisReq MitosisUpgradeRequest
	roundtrip("mitosisUpgradeRequest", fixture.MitosisUpgradeRequest, &mitosisReq)

	var mitosisRun MitosisUpgradeRun
	roundtrip("mitosisUpgradeRun", fixture.MitosisUpgradeRun, &mitosisRun)
	if !mitosisRun.IsZeroDowntime() || len(mitosisRun.Steps) != 8 {
		t.Fatalf("valid mitosisUpgradeRun failed IsZeroDowntime or step count: %+v", mitosisRun)
	}

	var rollbackRun MitosisUpgradeRun
	roundtrip("mitosisRollbackRun", fixture.MitosisRollbackRun, &rollbackRun)
	if !rollbackRun.IsZeroDowntime() || !rollbackRun.RolledBack {
		t.Fatalf("valid mitosisRollbackRun failed IsZeroDowntime/RolledBack: %+v", rollbackRun)
	}

	if len(fixture.InvalidMitosisRuns) != 2 {
		t.Fatalf("expected 2 invalidMitosisRuns, got %d", len(fixture.InvalidMitosisRuns))
	}
	for i, rawBad := range fixture.InvalidMitosisRuns {
		var badRun MitosisUpgradeRun
		if err := json.Unmarshal(rawBad, &badRun); err != nil {
			t.Fatalf("unmarshal invalidMitosisRuns[%d]: %v", i, err)
		}
		if badRun.IsZeroDowntime() {
			t.Errorf("invalidMitosisRuns[%d] (%s) unexpectedly passed IsZeroDowntime()", i, badRun.RunID)
		}
	}

	// 9. Spawn, Promote, Retire & Topology API envelopes.
	var spawnReq LocusSpawnRequest
	roundtrip("locusSpawnRequest", fixture.LocusSpawnRequest, &spawnReq)
	if err := spawnReq.Validate(); err != nil || spawnReq.Count != 16 {
		t.Fatalf("locusSpawnRequest invalid or unexpected count: %+v err=%v", spawnReq, err)
	}
	if err := (LocusSpawnRequest{Count: 0, Role: LocusRoleFork}).Validate(); err == nil {
		t.Error("LocusSpawnRequest{Count: 0} expected validation error")
	}

	var spawnResp LocusSpawnResponse
	roundtrip("locusSpawnResponse", fixture.LocusSpawnResponse, &spawnResp)

	var promoteReq LocusPromoteRequest
	roundtrip("locusPromoteRequest", fixture.LocusPromoteRequest, &promoteReq)

	var promoteResp LocusPromoteResponse
	roundtrip("locusPromoteResponse", fixture.LocusPromoteResponse, &promoteResp)

	var retireReq LocusRetireRequest
	roundtrip("locusRetireRequest", fixture.LocusRetireRequest, &retireReq)

	var retireResp LocusRetireResponse
	roundtrip("locusRetireResponse", fixture.LocusRetireResponse, &retireResp)
	if retireResp.Retired.Role != LocusRoleRetired {
		t.Fatalf("retireResp.Retired.Role = %q, want retired", retireResp.Retired.Role)
	}

	var topo NoemaTopologyResponse
	roundtrip("noemaTopologyResponse", fixture.NoemaTopologyResponse, &topo)
	if topo.EntityName != AnimusEntitySpecies || topo.Protocol != AnimusCipherProtocol || len(topo.Loci) != 3 {
		t.Fatalf("unexpected NoemaTopologyResponse: %+v", topo)
	}
}
