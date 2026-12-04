package uiapp

import (
	"fmt"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) seedV03NoemaShowcaseFixtures(now time.Time) {
	ts := now.UTC().Format(time.RFC3339)
	exp := now.UTC().Add(30 * time.Minute).Format(time.RFC3339)
	prefixHash := protocol.SHA256Hex([]byte("noema-showcase-cognitive-prefix-v1"))
	if s.memoryFrame != nil && len(s.memoryFrame.PrefixHash) == 64 {
		prefixHash = s.memoryFrame.PrefixHash
	}

	fieldRootID := fmt.Sprintf("field-noema-%s-01", s.spec.Channel)
	primeAddr := s.spec.HTTPBindAddr
	shadowAddr := fmt.Sprintf("127.0.0.1:%d", s.spec.HTTPPort+10)

	lease := &protocol.SovereigntyLease{
		LeaseID:         "lease-noema-epoch-09",
		FieldRootID:     fieldRootID,
		HolderLocusID:   "locus-prime-01",
		PreviousPrimeID: protocol.Ptr("locus-shadow-01"),
		FencingEpoch:    9,
		IssuedAt:        ts,
		ExpiresAt:       exp,
		Reason:          "Upgraded primary reclaimed Prime sovereignty after encrypted delta sync",
		SignatureB64:    "showcase-ed25519-lease-sig-09",
	}

	mitosisRun := protocol.MitosisUpgradeRun{
		RunID:                  "mitosis-showcase-001",
		FieldRootID:            fieldRootID,
		Stage:                  protocol.MitosisStagePrimaryReclaimed,
		PrimaryLocusID:         "locus-prime-01",
		ShadowLocusID:          protocol.Ptr("locus-shadow-01"),
		ActiveSovereignLocusID: "locus-prime-01",
		StartEpoch:             7,
		CurrentEpoch:           9,
		CheckpointEnvelopeID:   protocol.Ptr("env-noema-ckpt-001"),
		DeltaEnvelopeID:        protocol.Ptr("env-noema-delta-002"),
		DroppedRequests:        0,
		HandoverLatencyMs:      18,
		RolledBack:             false,
		StartedAt:              ts,
		UpdatedAt:              ts,
		Summary:                "Living Mitosis completed with 0 dropped requests across epochs 7->8->9",
		Steps: []protocol.MitosisStepRecord{
			{
				Stage:        protocol.MitosisStageShadowSpawning,
				Timestamp:    ts,
				Detail:       "Spawned standby shadow locus with attenuated LineageCert",
				FencingEpoch: 7,
				DurationMs:   12,
			},
			{
				Stage:        protocol.MitosisStageCheckpointStreaming,
				Timestamp:    ts,
				Detail:       "Streamed relay-blind Animus Sovereign Cipher ChaCha20-Poly1305 checkpoint envelope",
				FencingEpoch: 7,
				DurationMs:   9,
			},
			{
				Stage:        protocol.MitosisStageShadowActingPrime,
				Timestamp:    ts,
				Detail:       "Issued SovereigntyLease epoch=8 to locus-shadow-01",
				FencingEpoch: 8,
				DurationMs:   6,
			},
			{
				Stage:        protocol.MitosisStagePrimaryUpgrading,
				Timestamp:    ts,
				Detail:       "Upgraded primary binary while shadow served all live traffic",
				FencingEpoch: 8,
				DurationMs:   380,
			},
			{
				Stage:        protocol.MitosisStageDeltaSyncBack,
				Timestamp:    ts,
				Detail:       "Synced encrypted delta envelope env-noema-delta-002 back to primary",
				FencingEpoch: 8,
				DurationMs:   7,
			},
			{
				Stage:        protocol.MitosisStagePrimaryReclaimed,
				Timestamp:    ts,
				Detail:       "Primary reclaimed sovereignty at epoch=9 with 0 dropped requests",
				FencingEpoch: 9,
				DurationMs:   5,
			},
		},
	}

	s.noemaTopology = &protocol.NoemaTopologyResponse{
		EntityName:          protocol.AnimusEntitySpecies,
		FieldRootID:         fieldRootID,
		Protocol:            protocol.AnimusCipherProtocol,
		CurrentFencingEpoch: 9,
		PrimeLocusID:        "locus-prime-01",
		ActiveLease:         lease,
		TotalParallelLoci:   3,
		MaxLineageDepth:     1,
		MitosisRuns:         []protocol.MitosisUpgradeRun{mitosisRun},
		Loci: []protocol.NoemaLocusDescriptor{
			{
				LocusID:             "locus-prime-01",
				FieldRootID:         fieldRootID,
				EntityName:          protocol.AnimusEntitySpecies,
				HostID:              "prime-01.example.com",
				Role:                protocol.LocusRolePrime,
				FencingEpoch:        9,
				LineageDepth:        0,
				Ed25519PublicKeyB64: "showcase-prime-ed25519-pk",
				X25519PublicKeyB64:  "showcase-prime-x25519-pk",
				BindAddr:            protocol.Ptr(primeAddr),
				Version:             s.version,
				CognitivePrefixHash: prefixHash,
				RatchetStep:         4,
				ActiveSessions:      3,
				Healthy:             true,
				Capabilities:        protocol.SovereignFullCapabilities(),
				SpawnedAt:           ts,
				LastHeartbeatAt:     ts,
			},
			{
				LocusID:             "locus-shadow-01",
				FieldRootID:         fieldRootID,
				EntityName:          protocol.AnimusEntitySpecies,
				HostID:              "shadow-01.example.com",
				Role:                protocol.LocusRoleStandby,
				FencingEpoch:        9,
				LineageDepth:        1,
				ParentLocusID:       protocol.Ptr("locus-prime-01"),
				Ed25519PublicKeyB64: "showcase-shadow-ed25519-pk",
				X25519PublicKeyB64:  "showcase-shadow-x25519-pk",
				BindAddr:            protocol.Ptr(shadowAddr),
				Version:             s.version,
				CognitivePrefixHash: prefixHash,
				RatchetStep:         4,
				ActiveSessions:      0,
				Healthy:             true,
				Capabilities:        protocol.ShadowStandbyCapabilities(),
				SpawnedAt:           ts,
				LastHeartbeatAt:     ts,
			},
			{
				LocusID:             "locus-fork-01",
				FieldRootID:         fieldRootID,
				EntityName:          protocol.AnimusEntitySpecies,
				HostID:              "prime-01.example.com",
				Role:                protocol.LocusRoleFork,
				FencingEpoch:        9,
				LineageDepth:        1,
				ParentLocusID:       protocol.Ptr("locus-prime-01"),
				Ed25519PublicKeyB64: "showcase-fork-ed25519-pk",
				X25519PublicKeyB64:  "showcase-fork-x25519-pk",
				Version:             s.version,
				CognitivePrefixHash: prefixHash,
				RatchetStep:         2,
				ActiveSessions:      1,
				Healthy:             true,
				Capabilities: protocol.LocusCapabilityMask{
					CanSpawn:        false,
					CanPromotePrime: true,
					CanReadMemory:   true,
					CanMutateCode:   true,
					CanHotUpgrade:   false,
				},
				SpawnedAt:       ts,
				LastHeartbeatAt: ts,
			},
		},
	}
}

func (s *Studio) simulateOfflineNoemaSpawn(count uint16, role protocol.LocusRole) int {
	if s.noemaTopology == nil {
		s.seedV03NoemaShowcaseFixtures(time.Now().UTC())
	}
	if count < 1 {
		count = 1
	}
	if role == "" {
		role = protocol.LocusRoleFork
	}
	topo := s.noemaTopology
	now := time.Now().UTC().Format(time.RFC3339)
	prefix := protocol.SHA256Hex([]byte("noema-showcase-cognitive-prefix-v1"))
	if len(topo.Loci) > 0 && len(topo.Loci[0].CognitivePrefixHash) == 64 {
		prefix = topo.Loci[0].CognitivePrefixHash
	}

	caps := protocol.LocusCapabilityMask{
		CanSpawn:        false,
		CanPromotePrime: true,
		CanReadMemory:   true,
		CanMutateCode:   role == protocol.LocusRoleFork,
		CanHotUpgrade:   false,
	}
	if role == protocol.LocusRoleShadow {
		caps = protocol.ShadowStandbyCapabilities()
	}

	for i := uint16(0); i < count; i++ {
		s.noemaSeq++
		prefixTag := "fork"
		host := "prime-01.example.com"
		var bind *string
		if role == protocol.LocusRoleShadow {
			prefixTag = "shadow"
			host = "shadow-01.example.com"
			addr := fmt.Sprintf("127.0.0.1:%d", s.spec.HTTPPort+20+s.noemaSeq)
			bind = protocol.Ptr(addr)
		}
		locusID := fmt.Sprintf("locus-%s-%02d", prefixTag, s.noemaSeq+1)
		topo.Loci = append(topo.Loci, protocol.NoemaLocusDescriptor{
			LocusID:             locusID,
			FieldRootID:         topo.FieldRootID,
			EntityName:          protocol.AnimusEntitySpecies,
			HostID:              host,
			Role:                role,
			FencingEpoch:        topo.CurrentFencingEpoch,
			LineageDepth:        1,
			ParentLocusID:       protocol.Ptr(topo.PrimeLocusID),
			Ed25519PublicKeyB64: "showcase-ed25519-" + locusID,
			X25519PublicKeyB64:  "showcase-x25519-" + locusID,
			BindAddr:            bind,
			Version:             s.version,
			CognitivePrefixHash: prefix,
			RatchetStep:         1,
			ActiveSessions:      0,
			Healthy:             true,
			Capabilities:        caps,
			SpawnedAt:           now,
			LastHeartbeatAt:     now,
		})
	}
	recomputeNoemaCounters(topo)
	return int(count)
}

func (s *Studio) simulateOfflineNoemaPromote(locusID string) bool {
	if s.noemaTopology == nil {
		return false
	}
	topo := s.noemaTopology
	targetIdx := -1
	for i := range topo.Loci {
		if topo.Loci[i].LocusID == locusID && topo.Loci[i].Role.IsActive() {
			targetIdx = i
			break
		}
	}
	if targetIdx < 0 {
		return false
	}
	prevPrimeID := topo.PrimeLocusID
	topo.CurrentFencingEpoch++
	now := time.Now().UTC()
	ts := now.Format(time.RFC3339)

	for i := range topo.Loci {
		if topo.Loci[i].LocusID == prevPrimeID && topo.Loci[i].LocusID != locusID {
			topo.Loci[i].Role = protocol.LocusRoleStandby
			topo.Loci[i].FencingEpoch = topo.CurrentFencingEpoch
			topo.Loci[i].LastHeartbeatAt = ts
		}
	}
	topo.Loci[targetIdx].Role = protocol.LocusRolePrime
	topo.Loci[targetIdx].FencingEpoch = topo.CurrentFencingEpoch
	topo.Loci[targetIdx].RatchetStep++
	topo.Loci[targetIdx].Capabilities = protocol.SovereignFullCapabilities()
	topo.Loci[targetIdx].LastHeartbeatAt = ts
	topo.PrimeLocusID = locusID
	topo.ActiveLease = &protocol.SovereigntyLease{
		LeaseID:         fmt.Sprintf("lease-noema-epoch-%02d", topo.CurrentFencingEpoch),
		FieldRootID:     topo.FieldRootID,
		HolderLocusID:   locusID,
		PreviousPrimeID: protocol.Ptr(prevPrimeID),
		FencingEpoch:    topo.CurrentFencingEpoch,
		IssuedAt:        ts,
		ExpiresAt:       now.Add(30 * time.Minute).Format(time.RFC3339),
		Reason:          fmt.Sprintf("Operator promoted %s to Prime sovereignty", locusID),
		SignatureB64:    fmt.Sprintf("showcase-ed25519-lease-sig-%d", topo.CurrentFencingEpoch),
	}
	recomputeNoemaCounters(topo)
	return true
}

func (s *Studio) simulateOfflineNoemaRetire(locusID string) bool {
	if s.noemaTopology == nil {
		return false
	}
	topo := s.noemaTopology
	if topo.PrimeLocusID == locusID {
		return false
	}
	ts := time.Now().UTC().Format(time.RFC3339)
	for i := range topo.Loci {
		if topo.Loci[i].LocusID == locusID {
			topo.Loci[i].Role = protocol.LocusRoleRetired
			topo.Loci[i].ActiveSessions = 0
			topo.Loci[i].LastHeartbeatAt = ts
			recomputeNoemaCounters(topo)
			return true
		}
	}
	return false
}

func (s *Studio) simulateOfflineMitosisUpgrade(simulateFailure bool) protocol.MitosisUpgradeRun {
	if s.noemaTopology == nil {
		s.seedV03NoemaShowcaseFixtures(time.Now().UTC())
	}
	topo := s.noemaTopology
	s.noemaSeq++
	now := time.Now().UTC()
	ts := now.Format(time.RFC3339)
	startEpoch := topo.CurrentFencingEpoch
	actingEpoch := startEpoch + 1
	shadowID := "locus-shadow-01"
	for _, loc := range topo.Loci {
		if (loc.Role == protocol.LocusRoleShadow || loc.Role == protocol.LocusRoleStandby) && loc.LocusID != topo.PrimeLocusID {
			shadowID = loc.LocusID
			break
		}
	}

	if simulateFailure {
		topo.CurrentFencingEpoch = actingEpoch
		run := protocol.MitosisUpgradeRun{
			RunID:                  fmt.Sprintf("mitosis-rollback-%03d", s.noemaSeq),
			FieldRootID:            topo.FieldRootID,
			Stage:                  protocol.MitosisStageRolledBackToShadow,
			PrimaryLocusID:         topo.PrimeLocusID,
			ShadowLocusID:          protocol.Ptr(shadowID),
			ActiveSovereignLocusID: shadowID,
			StartEpoch:             startEpoch,
			CurrentEpoch:           actingEpoch,
			CheckpointEnvelopeID:   protocol.Ptr(fmt.Sprintf("env-noema-ckpt-%03d", s.noemaSeq)),
			DroppedRequests:        0,
			HandoverLatencyMs:      11,
			RolledBack:             true,
			StartedAt:              ts,
			UpdatedAt:              ts,
			Summary:                "Simulated primary readiness failure; shadow retained ActingPrime with 0 dropped requests",
			Steps: []protocol.MitosisStepRecord{
				{Stage: protocol.MitosisStageShadowSpawning, Timestamp: ts, Detail: "Verified hot-standby shadow locus " + shadowID, FencingEpoch: startEpoch, DurationMs: 6},
				{Stage: protocol.MitosisStageCheckpointStreaming, Timestamp: ts, Detail: "Streamed Animus Sovereign Cipher ChaCha20-Poly1305 cognitive checkpoint", FencingEpoch: startEpoch, DurationMs: 8},
				{Stage: protocol.MitosisStageShadowActingPrime, Timestamp: ts, Detail: fmt.Sprintf("Shadow assumed ActingPrime at epoch=%d", actingEpoch), FencingEpoch: actingEpoch, DurationMs: 5},
				{Stage: protocol.MitosisStagePrimaryUpgrading, Timestamp: ts, Detail: "Simulated candidate readiness probe failure on primary", FencingEpoch: actingEpoch, DurationMs: 42},
				{Stage: protocol.MitosisStageRolledBackToShadow, Timestamp: ts, Detail: "Rolled back cleanly; shadow retained ActingPrime with 0 dropped requests", FencingEpoch: actingEpoch, DurationMs: 11},
			},
		}
		for i := range topo.Loci {
			if topo.Loci[i].LocusID == shadowID {
				topo.Loci[i].Role = protocol.LocusRoleActingPrime
				topo.Loci[i].FencingEpoch = actingEpoch
				topo.Loci[i].RatchetStep++
			} else if topo.Loci[i].LocusID == topo.PrimeLocusID {
				topo.Loci[i].Role = protocol.LocusRoleDraining
				topo.Loci[i].FencingEpoch = actingEpoch
			}
		}
		topo.PrimeLocusID = shadowID
		topo.MitosisRuns = append([]protocol.MitosisUpgradeRun{run}, topo.MitosisRuns...)
		recomputeNoemaCounters(topo)
		return run
	}

	finalEpoch := startEpoch + 2
	topo.CurrentFencingEpoch = finalEpoch
	run := protocol.MitosisUpgradeRun{
		RunID:                  fmt.Sprintf("mitosis-run-%03d", s.noemaSeq),
		FieldRootID:            topo.FieldRootID,
		Stage:                  protocol.MitosisStagePrimaryReclaimed,
		PrimaryLocusID:         topo.PrimeLocusID,
		ShadowLocusID:          protocol.Ptr(shadowID),
		ActiveSovereignLocusID: topo.PrimeLocusID,
		StartEpoch:             startEpoch,
		CurrentEpoch:           finalEpoch,
		CheckpointEnvelopeID:   protocol.Ptr(fmt.Sprintf("env-noema-ckpt-%03d", s.noemaSeq)),
		DeltaEnvelopeID:        protocol.Ptr(fmt.Sprintf("env-noema-delta-%03d", s.noemaSeq)),
		DroppedRequests:        0,
		HandoverLatencyMs:      14,
		RolledBack:             false,
		StartedAt:              ts,
		UpdatedAt:              ts,
		Summary:                fmt.Sprintf("Living Mitosis completed with 0 dropped requests across epochs %d->%d->%d", startEpoch, actingEpoch, finalEpoch),
		Steps: []protocol.MitosisStepRecord{
			{Stage: protocol.MitosisStageShadowSpawning, Timestamp: ts, Detail: "Verified standby shadow locus " + shadowID, FencingEpoch: startEpoch, DurationMs: 9},
			{Stage: protocol.MitosisStageCheckpointStreaming, Timestamp: ts, Detail: "Streamed relay-blind Animus Sovereign Cipher ChaCha20-Poly1305 checkpoint", FencingEpoch: startEpoch, DurationMs: 8},
			{Stage: protocol.MitosisStageShadowActingPrime, Timestamp: ts, Detail: fmt.Sprintf("Shadow assumed ActingPrime at epoch=%d", actingEpoch), FencingEpoch: actingEpoch, DurationMs: 6},
			{Stage: protocol.MitosisStagePrimaryUpgrading, Timestamp: ts, Detail: "Hot-upgraded primary binary while shadow served live sessions", FencingEpoch: actingEpoch, DurationMs: 340},
			{Stage: protocol.MitosisStageDeltaSyncBack, Timestamp: ts, Detail: "Synced encrypted Animus Sovereign Cipher delta envelope back to primary", FencingEpoch: actingEpoch, DurationMs: 6},
			{Stage: protocol.MitosisStagePrimaryReclaimed, Timestamp: ts, Detail: fmt.Sprintf("Primary reclaimed sovereignty at epoch=%d with 0 dropped requests", finalEpoch), FencingEpoch: finalEpoch, DurationMs: 5},
		},
	}
	for i := range topo.Loci {
		if topo.Loci[i].LocusID == topo.PrimeLocusID {
			topo.Loci[i].Role = protocol.LocusRolePrime
			topo.Loci[i].FencingEpoch = finalEpoch
			topo.Loci[i].RatchetStep++
		} else if topo.Loci[i].LocusID == shadowID {
			topo.Loci[i].Role = protocol.LocusRoleStandby
			topo.Loci[i].FencingEpoch = finalEpoch
			topo.Loci[i].RatchetStep++
		}
	}
	topo.MitosisRuns = append([]protocol.MitosisUpgradeRun{run}, topo.MitosisRuns...)
	recomputeNoemaCounters(topo)
	return run
}

func recomputeNoemaCounters(topo *protocol.NoemaTopologyResponse) {
	if topo == nil {
		return
	}
	active := 0
	var maxDepth uint16
	for _, loc := range topo.Loci {
		if loc.Role.IsActive() {
			active++
			if loc.LineageDepth > maxDepth {
				maxDepth = loc.LineageDepth
			}
		}
	}
	topo.TotalParallelLoci = active
	topo.MaxLineageDepth = maxDepth
}
