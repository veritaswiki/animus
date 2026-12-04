package uiapp

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) refreshNoemaTopology() {
	if s.client.Mode() == daemon.ModeOffline {
		s.setNotice(ToneInfo, "NOEMA Field showing offline showcase ("+s.noemaStatusSummary()+")")
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		topo, err := s.client.GetNoemaTopology(ctx)
		s.RunOnUI(func() {
			if err != nil {
				s.setNotice(ToneWarning, "NOEMA topology sync failed: "+err.Error())
				return
			}
			s.noemaLive = true
			s.applyNoemaTopology(topo)
			s.setNotice(ToneSuccess, fmt.Sprintf("NOEMA synced: Epoch #%d · %d active loci", topo.CurrentFencingEpoch, s.noemaActiveLocusCount()))
		})
	})
}

func (s *Studio) spawnNoemaLoci(count uint16, role protocol.LocusRole) {
	if count < 1 {
		count = 1
	}
	if role == "" {
		role = protocol.LocusRoleFork
	}

	if s.client.Mode() == daemon.ModeOffline {
		spawned := s.simulateOfflineNoemaSpawn(count, role)
		s.setNotice(ToneSuccess, fmt.Sprintf("Spawned +%d %s locus/loci (offline showcase · %d active)", spawned, role, s.noemaActiveLocusCount()))
		return
	}

	req := protocol.DefaultLocusSpawnRequest(count, role)
	if s.noemaTopology != nil && s.noemaTopology.PrimeLocusID != "" {
		req.ParentLocusID = protocol.Ptr(s.noemaTopology.PrimeLocusID)
	}
	if role == protocol.LocusRoleShadow {
		caps := protocol.ShadowStandbyCapabilities()
		req.Capabilities = &caps
	}

	s.noemaBusy = true
	s.runAsync(15*time.Second, func(ctx context.Context) {
		resp, err := s.client.SpawnNoemaLoci(ctx, req)
		var refreshed *daemon.NoemaTopologyResponse
		if err == nil {
			refreshed, _ = s.client.GetNoemaTopology(ctx)
		}
		s.RunOnUI(func() {
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, fmt.Sprintf("NOEMA spawn +%d %s failed: %s", count, role, err.Error()))
				return
			}
			s.noemaLive = true
			if refreshed != nil {
				s.applyNoemaTopology(refreshed)
			} else if resp != nil && s.noemaTopology != nil {
				s.noemaTopology.CurrentFencingEpoch = resp.FencingEpoch
				s.noemaTopology.Loci = append(s.noemaTopology.Loci, resp.Spawned...)
				s.noemaTopology.TotalParallelLoci = resp.TotalActiveLoci
			}
			n := int(count)
			if resp != nil && len(resp.Spawned) > 0 {
				n = len(resp.Spawned)
			}
			s.setNotice(ToneSuccess, fmt.Sprintf("Spawned +%d %s locus/loci · %d active", n, role, s.noemaActiveLocusCount()))
		})
	})
}

func (s *Studio) promoteNoemaLocus(locusID string) {
	locusID = strings.TrimSpace(locusID)
	if locusID == "" {
		return
	}

	if s.client.Mode() == daemon.ModeOffline {
		if ok := s.simulateOfflineNoemaPromote(locusID); !ok {
			s.setNotice(ToneWarning, "Unable to promote locus "+locusID)
			return
		}
		s.setNotice(ToneSuccess, fmt.Sprintf("Promoted %s -> PRIME (Epoch #%d)", locusID, s.noemaTopology.CurrentFencingEpoch))
		return
	}

	req := protocol.DefaultLocusPromoteRequest("Operator promoted locus via Desktop NOEMA Workbench")
	s.noemaBusy = true
	s.runAsync(12*time.Second, func(ctx context.Context) {
		resp, err := s.client.PromoteNoemaLocus(ctx, locusID, &req)
		var refreshed *daemon.NoemaTopologyResponse
		if err == nil {
			refreshed, _ = s.client.GetNoemaTopology(ctx)
		}
		s.RunOnUI(func() {
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, fmt.Sprintf("Promote %s failed: %s", locusID, err.Error()))
				return
			}
			s.noemaLive = true
			if refreshed != nil {
				s.applyNoemaTopology(refreshed)
			} else if resp != nil && s.noemaTopology != nil {
				s.applyPromoteFallback(resp)
			}
			epoch := uint64(0)
			if resp != nil {
				epoch = resp.Lease.FencingEpoch
			}
			s.setNotice(ToneSuccess, fmt.Sprintf("Promoted %s -> PRIME (Epoch #%d)", locusID, epoch))
		})
	})
}

func (s *Studio) applyPromoteFallback(resp *daemon.LocusPromoteResponse) {
	if s.noemaTopology == nil || resp == nil {
		return
	}
	s.noemaTopology.CurrentFencingEpoch = resp.Lease.FencingEpoch
	s.noemaTopology.PrimeLocusID = resp.NewPrime.LocusID
	leaseCopy := resp.Lease
	s.noemaTopology.ActiveLease = &leaseCopy
	for i := range s.noemaTopology.Loci {
		if s.noemaTopology.Loci[i].LocusID == resp.NewPrime.LocusID {
			s.noemaTopology.Loci[i] = resp.NewPrime
		} else if resp.PreviousPrime != nil && s.noemaTopology.Loci[i].LocusID == resp.PreviousPrime.LocusID {
			s.noemaTopology.Loci[i] = *resp.PreviousPrime
		}
	}
}

func (s *Studio) retireNoemaLocus(locusID string) {
	locusID = strings.TrimSpace(locusID)
	if locusID == "" {
		return
	}

	if s.client.Mode() == daemon.ModeOffline {
		if ok := s.simulateOfflineNoemaRetire(locusID); !ok {
			s.setNotice(ToneWarning, "Cannot retire sovereign Prime locus "+locusID)
			return
		}
		s.setNotice(ToneSuccess, fmt.Sprintf("Retired locus %s (%d active remaining)", locusID, s.noemaActiveLocusCount()))
		return
	}

	req := protocol.DefaultLocusRetireRequest("Operator retired locus via Desktop NOEMA Workbench")
	s.noemaBusy = true
	s.runAsync(12*time.Second, func(ctx context.Context) {
		resp, err := s.client.RetireNoemaLocus(ctx, locusID, &req)
		var refreshed *daemon.NoemaTopologyResponse
		if err == nil {
			refreshed, _ = s.client.GetNoemaTopology(ctx)
		}
		s.RunOnUI(func() {
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, fmt.Sprintf("Retire %s failed: %s", locusID, err.Error()))
				return
			}
			s.noemaLive = true
			if refreshed != nil {
				s.applyNoemaTopology(refreshed)
			} else if resp != nil && s.noemaTopology != nil {
				for i := range s.noemaTopology.Loci {
					if s.noemaTopology.Loci[i].LocusID == resp.Retired.LocusID {
						s.noemaTopology.Loci[i] = resp.Retired
						break
					}
				}
				s.noemaTopology.TotalParallelLoci = resp.RemainingActiveLoci
			}
			s.setNotice(ToneSuccess, fmt.Sprintf("Retired locus %s (%d active remaining)", locusID, s.noemaActiveLocusCount()))
		})
	})
}

func (s *Studio) triggerMitosisUpgrade(simulateFailure bool) {
	if s.client.Mode() == daemon.ModeOffline {
		run := s.simulateOfflineMitosisUpgrade(simulateFailure)
		tone := ToneSuccess
		if run.RolledBack {
			tone = ToneWarning
		}
		s.setNotice(tone, fmt.Sprintf("Mitosis %s: %s (dropped=%d, %dms)", run.RunID, run.Stage.DisplayLabel(), run.DroppedRequests, run.HandoverLatencyMs))
		return
	}

	reason := "Zero-downtime NOEMA Living Mitosis hot upgrade from Desktop Studio"
	if simulateFailure {
		reason = "Simulated primary failure rollback verification from Desktop Studio"
	}
	req := protocol.DefaultMitosisUpgradeRequest(reason, simulateFailure)

	s.noemaBusy = true
	s.runAsync(30*time.Second, func(ctx context.Context) {
		run, err := s.client.TriggerMitosisUpgrade(ctx, req)
		var refreshed *daemon.NoemaTopologyResponse
		if err == nil {
			refreshed, _ = s.client.GetNoemaTopology(ctx)
		}
		s.RunOnUI(func() {
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, "Living Mitosis upgrade failed: "+err.Error())
				return
			}
			s.noemaLive = true
			if refreshed != nil {
				s.applyNoemaTopology(refreshed)
			}
			if run != nil && s.noemaTopology != nil {
				s.prependMitosisRunIfMissing(*run)
				s.noemaTopology.CurrentFencingEpoch = max(s.noemaTopology.CurrentFencingEpoch, run.CurrentEpoch)
			}
			if run != nil {
				tone := ToneSuccess
				if run.RolledBack {
					tone = ToneWarning
				} else if !run.IsZeroDowntime() {
					tone = ToneDanger
				}
				s.setNotice(tone, fmt.Sprintf("Mitosis %s: %s (dropped=%d, %dms)", run.RunID, run.Stage.DisplayLabel(), run.DroppedRequests, run.HandoverLatencyMs))
			}
		})
	})
}

func (s *Studio) prependMitosisRunIfMissing(run protocol.MitosisUpgradeRun) {
	if s.noemaTopology == nil {
		return
	}
	for i := range s.noemaTopology.MitosisRuns {
		if s.noemaTopology.MitosisRuns[i].RunID == run.RunID {
			s.noemaTopology.MitosisRuns[i] = run
			return
		}
	}
	s.noemaTopology.MitosisRuns = append([]protocol.MitosisUpgradeRun{run}, s.noemaTopology.MitosisRuns...)
}
