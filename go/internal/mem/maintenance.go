package mem

import (
	"context"
	"math"
	"os"
	"path/filepath"
	"strings"
	"time"
)

func (s *Store) Decay(ctx context.Context, factor, minWeight float64) (int, error) {
	if err := checkCtx(ctx); err != nil {
		return 0, err
	}
	if math.IsNaN(factor) || math.IsInf(factor, 0) || factor <= 0 || factor > 1.0 ||
		math.IsNaN(minWeight) || math.IsInf(minWeight, 0) || minWeight < 0 {
		return 0, ErrInvalidDecayParam
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	now, pruned := time.Now().UTC(), 0
	for i := range s.states {
		if s.states[i].Status == StatusActive {
			s.states[i].Weight *= factor
			if s.states[i].Weight < minWeight {
				s.states[i].Status, s.states[i].UpdatedAt = StatusTombstone, now
				pruned++
			}
		}
	}
	for i := range s.facts {
		if s.facts[i].Status == StatusActive {
			s.facts[i].Weight *= factor
			if s.facts[i].Weight < minWeight {
				s.facts[i].Status, s.facts[i].UpdatedAt = StatusTombstone, now
				pruned++
			}
		}
	}
	if err := s.persistLocked(); err != nil {
		return 0, err
	}
	return pruned, nil
}

func (s *Store) Compact(ctx context.Context) (CompactStats, error) {
	if err := checkCtx(ctx); err != nil {
		return CompactStats{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	var stats CompactStats
	referencedBlobs := make(map[string]struct{})
	keptStates := make([]StateEntry, 0, len(s.states))
	for _, st := range s.states {
		if st.Status == StatusSuperseded || st.Status == StatusTombstone {
			stats.RemovedStates++
			continue
		}
		keptStates = append(keptStates, st)
		if hexHash, err := parseBlobRef(st.BlobRef); err == nil {
			referencedBlobs[hexHash+".gz"] = struct{}{}
		}
	}
	keptFacts := make([]FactEntry, 0, len(s.facts))
	for _, fc := range s.facts {
		if fc.Status == StatusTombstone {
			stats.RemovedFacts++
			continue
		}
		keptFacts = append(keptFacts, fc)
		if hexHash, err := parseBlobRef(fc.BlobRef); err == nil {
			referencedBlobs[hexHash+".gz"] = struct{}{}
		}
	}
	prevStates, prevFacts := s.states, s.facts
	s.states, s.facts = keptStates, keptFacts
	if err := s.persistLocked(); err != nil {
		s.states, s.facts = prevStates, prevFacts
		return CompactStats{}, err
	}
	entries, err := os.ReadDir(s.blobsDir)
	if err != nil {
		return CompactStats{}, err
	}
	for _, entry := range entries {
		name := entry.Name()
		if !strings.HasSuffix(name, ".gz") {
			continue
		}
		if _, ok := referencedBlobs[name]; ok {
			stats.RetainedBlobs++
		} else if os.Remove(filepath.Join(s.blobsDir, name)) == nil {
			stats.RemovedBlobs++
		}
	}
	stats.RetainedStates, stats.RetainedFacts = len(keptStates), len(keptFacts)
	return stats, nil
}

func (s *Store) Stats() StoreStats {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var st StoreStats
	for _, item := range s.states {
		switch item.Status {
		case StatusActive:
			st.ActiveStates++
		case StatusSuperseded:
			st.SupersededStates++
		case StatusTombstone:
			st.TombstoneStates++
		case StatusQuarantined:
			st.QuarantinedStates++
		}
	}
	for _, item := range s.facts {
		switch item.Status {
		case StatusActive:
			st.ActiveFacts++
		case StatusQuarantined:
			st.QuarantinedFacts++
		}
	}
	if entries, err := os.ReadDir(s.blobsDir); err == nil {
		for _, entry := range entries {
			if strings.HasSuffix(entry.Name(), ".gz") {
				st.BlobCount++
			}
		}
	}
	return st
}
