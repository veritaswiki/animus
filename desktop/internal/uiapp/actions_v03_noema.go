package uiapp

import (
	"context"
	"strings"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/daemon"
	"github.com/veritaswiki/animus/desktop/internal/i18n"
	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

func (s *Studio) refreshNoemaTopology() {
	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		epoch := uint64(0)
		if s.noemaTopology != nil {
			epoch = s.noemaTopology.CurrentFencingEpoch
		}
		s.setNotice(ToneInfo, i18n.T(loc, "notice.noema_offline", epoch, s.noemaActiveLocusCount()))
		return
	}
	s.runAsync(8*time.Second, func(ctx context.Context) {
		topo, err := s.client.GetNoemaTopology(ctx)
		s.RunOnUI(func() {
			loc := s.activeLocale()
			if err != nil {
				s.setNotice(ToneWarning, i18n.T(loc, "notice.noema_sync_failed", err.Error()))
				return
			}
			s.noemaLive = true
			s.applyNoemaTopology(topo)
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_synced", topo.CurrentFencingEpoch, s.noemaActiveLocusCount()))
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

	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		spawned := s.simulateOfflineNoemaSpawn(count, role)
		s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_spawned", spawned, localizedLocusRole(loc, role), s.noemaActiveLocusCount()))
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
			loc := s.activeLocale()
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.noema_spawn_failed", count, localizedLocusRole(loc, role), err.Error()))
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
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_spawned", n, localizedLocusRole(loc, role), s.noemaActiveLocusCount()))
		})
	})
}

func (s *Studio) promoteNoemaLocus(locusID string) {
	locusID = strings.TrimSpace(locusID)
	if locusID == "" {
		return
	}

	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		if ok := s.simulateOfflineNoemaPromote(locusID); !ok {
			s.setNotice(ToneWarning, i18n.T(loc, "notice.noema_promote_failed", locusID, i18n.T(loc, "common.none")))
			return
		}
		s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_promoted", locusID, s.noemaTopology.CurrentFencingEpoch))
		return
	}

	req := protocol.DefaultLocusPromoteRequest("Operator promoted locus via Desktop Workbench")
	s.noemaBusy = true
	s.runAsync(12*time.Second, func(ctx context.Context) {
		resp, err := s.client.PromoteNoemaLocus(ctx, locusID, &req)
		var refreshed *daemon.NoemaTopologyResponse
		if err == nil {
			refreshed, _ = s.client.GetNoemaTopology(ctx)
		}
		s.RunOnUI(func() {
			loc := s.activeLocale()
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.noema_promote_failed", locusID, err.Error()))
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
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_promoted", locusID, epoch))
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

	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		if ok := s.simulateOfflineNoemaRetire(locusID); !ok {
			s.setNotice(ToneWarning, i18n.T(loc, "notice.noema_retire_prime", locusID))
			return
		}
		s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_retired", locusID, s.noemaActiveLocusCount()))
		return
	}

	req := protocol.DefaultLocusRetireRequest("Operator retired locus via Desktop Workbench")
	s.noemaBusy = true
	s.runAsync(12*time.Second, func(ctx context.Context) {
		resp, err := s.client.RetireNoemaLocus(ctx, locusID, &req)
		var refreshed *daemon.NoemaTopologyResponse
		if err == nil {
			refreshed, _ = s.client.GetNoemaTopology(ctx)
		}
		s.RunOnUI(func() {
			loc := s.activeLocale()
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.noema_retire_failed", locusID, err.Error()))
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
			s.setNotice(ToneSuccess, i18n.T(loc, "notice.noema_retired", locusID, s.noemaActiveLocusCount()))
		})
	})
}

func (s *Studio) triggerMitosisUpgrade(simulateFailure bool) {
	loc := s.activeLocale()
	if s.client.Mode() == daemon.ModeOffline {
		run := s.simulateOfflineMitosisUpgrade(simulateFailure)
		tone := ToneSuccess
		if run.RolledBack {
			tone = ToneWarning
		}
		s.setNotice(tone, i18n.T(loc, "notice.mitosis_done", run.RunID, run.Stage.DisplayLabel(), run.DroppedRequests, run.HandoverLatencyMs))
		return
	}

	reason := "Zero-downtime handover upgrade from Desktop Studio"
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
			loc := s.activeLocale()
			s.noemaBusy = false
			if err != nil {
				s.setNotice(ToneDanger, i18n.T(loc, "notice.mitosis_failed", err.Error()))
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
				s.setNotice(tone, i18n.T(loc, "notice.mitosis_done", run.RunID, run.Stage.DisplayLabel(), run.DroppedRequests, run.HandoverLatencyMs))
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
