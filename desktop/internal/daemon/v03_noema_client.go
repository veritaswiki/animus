package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strings"

	"github.com/veritaswiki/animus/desktop/internal/protocol"
)

// Canonical v0.3.0 Project NOEMA & NOEMA-CIPHER v1 wire DTO aliases rooted in internal/protocol.
type (
	LocusRole             = protocol.LocusRole
	LocusCapabilityMask   = protocol.LocusCapabilityMask
	LocusLineageCert      = protocol.LocusLineageCert
	NoemaLocusDescriptor  = protocol.NoemaLocusDescriptor
	NoemaHandshakeInit    = protocol.NoemaHandshakeInit
	NoemaHandshakeAck     = protocol.NoemaHandshakeAck
	NoemaSealedEnvelope   = protocol.NoemaSealedEnvelope
	NoemaEnvelopeAck      = protocol.NoemaEnvelopeAck
	SovereigntyLease      = protocol.SovereigntyLease
	MitosisStage          = protocol.MitosisStage
	MitosisStepRecord     = protocol.MitosisStepRecord
	MitosisUpgradeRequest = protocol.MitosisUpgradeRequest
	MitosisUpgradeRun     = protocol.MitosisUpgradeRun
	LocusSpawnRequest     = protocol.LocusSpawnRequest
	LocusSpawnResponse    = protocol.LocusSpawnResponse
	LocusPromoteRequest   = protocol.LocusPromoteRequest
	LocusPromoteResponse  = protocol.LocusPromoteResponse
	LocusRetireRequest    = protocol.LocusRetireRequest
	LocusRetireResponse   = protocol.LocusRetireResponse
	NoemaTopologyResponse = protocol.NoemaTopologyResponse
)

// GetNoemaTopology calls GET /api/v1/noema/topology to fetch the polycentric NOEMA field topology,
// active SovereigntyLease, and Living Mitosis upgrade history.
func (c *Client) GetNoemaTopology(ctx context.Context) (*NoemaTopologyResponse, error) {
	var out NoemaTopologyResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodGet,
		path:   "/api/v1/noema/topology",
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// SpawnNoemaLoci calls POST /api/v1/noema/loci/spawn to spawn one or more parallel NOEMA loci
// with offline attenuated lineage delegation.
func (c *Client) SpawnNoemaLoci(ctx context.Context, req LocusSpawnRequest) (*LocusSpawnResponse, error) {
	if req.Count == 0 {
		req.Count = 1
	}
	if req.Role == "" {
		req.Role = protocol.LocusRoleFork
	}
	if err := req.Validate(); err != nil {
		return nil, err
	}
	var out LocusSpawnResponse
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   "/api/v1/noema/loci/spawn",
		body:   req,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// PromoteNoemaLocus calls POST /api/v1/noema/loci/{id}/promote to transfer Prime sovereignty
// under a strictly monotonic Fencing Epoch lease.
func (c *Client) PromoteNoemaLocus(ctx context.Context, locusID string, req *LocusPromoteRequest) (*LocusPromoteResponse, error) {
	locusID = strings.TrimSpace(locusID)
	if locusID == "" {
		return nil, errors.New("locusID is required")
	}
	body := protocol.DefaultLocusPromoteRequest("")
	if req != nil {
		body = *req
	}
	var out LocusPromoteResponse
	path := fmt.Sprintf("/api/v1/noema/loci/%s/promote", url.PathEscape(locusID))
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   path,
		body:   body,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// RetireNoemaLocus calls POST /api/v1/noema/loci/{id}/retire to drain and retire a non-sovereign locus.
func (c *Client) RetireNoemaLocus(ctx context.Context, locusID string, req *LocusRetireRequest) (*LocusRetireResponse, error) {
	locusID = strings.TrimSpace(locusID)
	if locusID == "" {
		return nil, errors.New("locusID is required")
	}
	body := protocol.DefaultLocusRetireRequest("")
	if req != nil {
		body = *req
	}
	var out LocusRetireResponse
	path := fmt.Sprintf("/api/v1/noema/loci/%s/retire", url.PathEscape(locusID))
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   path,
		body:   body,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}

// TriggerMitosisUpgrade calls POST /api/v1/noema/mitosis to execute a zero-downtime
// Living Mitosis shadow handover and primary hot-upgrade run.
func (c *Client) TriggerMitosisUpgrade(ctx context.Context, req MitosisUpgradeRequest) (*MitosisUpgradeRun, error) {
	var out MitosisUpgradeRun
	if err := c.doJSON(ctx, jsonRequestOpts{
		method: http.MethodPost,
		path:   "/api/v1/noema/mitosis",
		body:   req,
	}, &out); err != nil {
		return nil, err
	}
	return &out, nil
}
