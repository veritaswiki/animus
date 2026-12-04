package protocol

import (
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

// --- Animus Polycentric Field Core Contracts (crates/animus-protocol/src/noema.rs) ---

const (
	// NoemaCipherProtocol is the canonical wire identifier for Animus Sovereign Cipher v1 (wire `noema-cipher/v1`).
	NoemaCipherProtocol = "noema-cipher/v1"
	// AnimusCipherProtocol is the canonical Animus brand alias for NoemaCipherProtocol.
	AnimusCipherProtocol = NoemaCipherProtocol
	// AnimusEntitySpecies is the canonical autonomous entity species name for Animus.
	AnimusEntitySpecies = "Animus"
	// NoemaEntitySpecies is a backwards-compatible alias for AnimusEntitySpecies ("Animus").
	NoemaEntitySpecies = AnimusEntitySpecies
	// NoemaLineageCertDomain is the Ed25519 domain separator for LocusLineageCert transcripts.
	NoemaLineageCertDomain = "noema-lineage-cert-v1"
	// NoemaHandshakeInitDomain is the Ed25519 domain separator for NoemaHandshakeInit transcripts.
	NoemaHandshakeInitDomain = "noema-handshake-init-v1"
	// NoemaHandshakeAckDomain is the Ed25519 domain separator for NoemaHandshakeAck transcripts.
	NoemaHandshakeAckDomain = "noema-handshake-ack-v1"
	// NoemaSovereigntyLeaseDomain is the Ed25519 domain separator for SovereigntyLease transcripts.
	NoemaSovereigntyLeaseDomain = "noema-sovereignty-lease-v1"
	// NoemaEnvelopeAADDomain is the ChaCha20-Poly1305 AAD domain separator for NoemaSealedEnvelope.
	NoemaEnvelopeAADDomain = "noema-envelope-aad-v1"
	// NoemaAEADNonceBytes is the canonical 96-bit ChaCha20-Poly1305 nonce length.
	NoemaAEADNonceBytes = 12
)

// LocusRole represents the fluid sovereignty role of a locus inside a polycentric NOEMA field.
type LocusRole string

const (
	LocusRolePrime       LocusRole = "prime"
	LocusRoleActingPrime LocusRole = "acting_prime"
	LocusRoleShadow      LocusRole = "shadow"
	LocusRoleFork        LocusRole = "fork"
	LocusRoleDraining    LocusRole = "draining"
	LocusRoleStandby     LocusRole = "standby"
	LocusRoleRetired     LocusRole = "retired"
)

// AllLocusRoles returns all 7 canonical NOEMA locus roles in deterministic lifecycle order.
func AllLocusRoles() []LocusRole {
	return []LocusRole{
		LocusRolePrime,
		LocusRoleActingPrime,
		LocusRoleShadow,
		LocusRoleFork,
		LocusRoleDraining,
		LocusRoleStandby,
		LocusRoleRetired,
	}
}

// ParseLocusRole strictly parses a wire role string (case-insensitive) and rejects unknown roles.
func ParseLocusRole(raw string) (LocusRole, error) {
	switch LocusRole(strings.ToLower(strings.TrimSpace(raw))) {
	case LocusRolePrime:
		return LocusRolePrime, nil
	case LocusRoleActingPrime:
		return LocusRoleActingPrime, nil
	case LocusRoleShadow:
		return LocusRoleShadow, nil
	case LocusRoleFork:
		return LocusRoleFork, nil
	case LocusRoleDraining:
		return LocusRoleDraining, nil
	case LocusRoleStandby:
		return LocusRoleStandby, nil
	case LocusRoleRetired:
		return LocusRoleRetired, nil
	default:
		return "", fmt.Errorf("invalid NOEMA locus role %q", raw)
	}
}

// Valid reports whether r is one of the 7 canonical NOEMA locus roles.
func (r LocusRole) Valid() bool {
	_, err := ParseLocusRole(string(r))
	return err == nil
}

// IsSovereign reports whether this locus currently exercises field sovereignty.
func (r LocusRole) IsSovereign() bool {
	return r == LocusRolePrime || r == LocusRoleActingPrime
}

// IsActive reports whether this locus is active in the field (not retired).
func (r LocusRole) IsActive() bool {
	return r != LocusRoleRetired
}

// DisplayLabel returns an operator-facing uppercase badge label for UI display.
func (r LocusRole) DisplayLabel() string {
	switch r {
	case LocusRolePrime:
		return "PRIME"
	case LocusRoleActingPrime:
		return "ACTING PRIME"
	case LocusRoleShadow:
		return "SHADOW"
	case LocusRoleFork:
		return "FORK"
	case LocusRoleDraining:
		return "DRAINING"
	case LocusRoleStandby:
		return "STANDBY"
	case LocusRoleRetired:
		return "RETIRED"
	default:
		return strings.ToUpper(string(r))
	}
}

// LocusCapabilityMask represents cryptographically delegated capability bits for a NOEMA locus.
type LocusCapabilityMask struct {
	CanSpawn        bool `json:"canSpawn"`
	CanPromotePrime bool `json:"canPromotePrime"`
	CanReadMemory   bool `json:"canReadMemory"`
	CanMutateCode   bool `json:"canMutateCode"`
	CanHotUpgrade   bool `json:"canHotUpgrade"`
}

// SovereignFullCapabilities returns the full capability mask held by the root / Prime locus.
func SovereignFullCapabilities() LocusCapabilityMask {
	return LocusCapabilityMask{
		CanSpawn:        true,
		CanPromotePrime: true,
		CanReadMemory:   true,
		CanMutateCode:   true,
		CanHotUpgrade:   true,
	}
}

// ShadowStandbyCapabilities returns the least-privilege mask for a hot-standby Shadow locus.
func ShadowStandbyCapabilities() LocusCapabilityMask {
	return LocusCapabilityMask{
		CanSpawn:        false,
		CanPromotePrime: true,
		CanReadMemory:   true,
		CanMutateCode:   false,
		CanHotUpgrade:   false,
	}
}

// IsSubsetOf reports whether every capability granted by m is also granted by parent.
// Enforces monotonic non-amplification across offline Ed25519 lineage delegation.
func (m LocusCapabilityMask) IsSubsetOf(parent LocusCapabilityMask) bool {
	return (!m.CanSpawn || parent.CanSpawn) &&
		(!m.CanPromotePrime || parent.CanPromotePrime) &&
		(!m.CanReadMemory || parent.CanReadMemory) &&
		(!m.CanMutateCode || parent.CanMutateCode) &&
		(!m.CanHotUpgrade || parent.CanHotUpgrade)
}

// Intersect attenuates m by intersecting every capability bit with parent.
func (m LocusCapabilityMask) Intersect(parent LocusCapabilityMask) LocusCapabilityMask {
	return LocusCapabilityMask{
		CanSpawn:        m.CanSpawn && parent.CanSpawn,
		CanPromotePrime: m.CanPromotePrime && parent.CanPromotePrime,
		CanReadMemory:   m.CanReadMemory && parent.CanReadMemory,
		CanMutateCode:   m.CanMutateCode && parent.CanMutateCode,
		CanHotUpgrade:   m.CanHotUpgrade && parent.CanHotUpgrade,
	}
}

// LocusLineageCert binds a child locus's Ed25519 + X25519 identity and attenuated capabilities
// to its parent locus for offline cryptographic lineage verification.
type LocusLineageCert struct {
	CertID              string              `json:"certId"`
	FieldRootID         string              `json:"fieldRootId"`
	LocusID             string              `json:"locusId"`
	ParentLocusID       *string             `json:"parentLocusId,omitempty"`
	LineageDepth        uint16              `json:"lineageDepth"`
	Ed25519PublicKeyB64 string              `json:"ed25519PublicKeyB64"`
	X25519PublicKeyB64  string              `json:"x25519PublicKeyB64"`
	Capabilities        LocusCapabilityMask `json:"capabilities"`
	FencingEpoch        uint64              `json:"fencingEpoch"`
	RevocationEpoch     uint64              `json:"revocationEpoch"`
	IssuedAt            string              `json:"issuedAt"`
	ExpiresAt           string              `json:"expiresAt"`
	IssuerSignatureB64  string              `json:"issuerSignatureB64"`
}

// CanonicalJCSPayload returns the RFC 8785 JCS canonical payload covering all certificate fields
// except issuerSignatureB64, matching Rust LocusLineageCert::canonical_jcs_payload byte-for-byte.
func (c LocusLineageCert) CanonicalJCSPayload() (string, error) {
	payload := struct {
		CertID              string              `json:"certId"`
		FieldRootID         string              `json:"fieldRootId"`
		LocusID             string              `json:"locusId"`
		ParentLocusID       *string             `json:"parentLocusId,omitempty"`
		LineageDepth        uint16              `json:"lineageDepth"`
		Ed25519PublicKeyB64 string              `json:"ed25519PublicKeyB64"`
		X25519PublicKeyB64  string              `json:"x25519PublicKeyB64"`
		Capabilities        LocusCapabilityMask `json:"capabilities"`
		FencingEpoch        uint64              `json:"fencingEpoch"`
		RevocationEpoch     uint64              `json:"revocationEpoch"`
		IssuedAt            string              `json:"issuedAt"`
		ExpiresAt           string              `json:"expiresAt"`
	}{
		CertID:              c.CertID,
		FieldRootID:         c.FieldRootID,
		LocusID:             c.LocusID,
		ParentLocusID:       c.ParentLocusID,
		LineageDepth:        c.LineageDepth,
		Ed25519PublicKeyB64: c.Ed25519PublicKeyB64,
		X25519PublicKeyB64:  c.X25519PublicKeyB64,
		Capabilities:        c.Capabilities,
		FencingEpoch:        c.FencingEpoch,
		RevocationEpoch:     c.RevocationEpoch,
		IssuedAt:            c.IssuedAt,
		ExpiresAt:           c.ExpiresAt,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	return CanonicalizeJSONJCS(raw)
}

// CanonicalSigningString returns the domain-separated Ed25519 signing transcript for c.
func (c LocusLineageCert) CanonicalSigningString() (string, error) {
	jcs, err := c.CanonicalJCSPayload()
	if err != nil {
		return "", err
	}
	return NoemaLineageCertDomain + "\n" + jcs, nil
}

// VerifySignature verifies c.IssuerSignatureB64 using the issuer's raw base64url Ed25519 public key.
func (c LocusLineageCert) VerifySignature(issuerPubKeyB64 string) error {
	transcript, err := c.CanonicalSigningString()
	if err != nil {
		return err
	}
	return verifyNoemaEd25519(issuerPubKeyB64, transcript, c.IssuerSignatureB64)
}

// ValidateDelegationFrom validates structural lineage invariants against an immediate parent certificate,
// enforcing field binding, monotonic depth increment, revocation epoch monotonicity, and capability attenuation.
func (c LocusLineageCert) ValidateDelegationFrom(parent LocusLineageCert) error {
	if err := ensureNoemaNonEmpty("certId", c.CertID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("fieldRootId", c.FieldRootID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("locusId", c.LocusID); err != nil {
		return err
	}
	if err := ensureNoemaBase64("ed25519PublicKeyB64", c.Ed25519PublicKeyB64); err != nil {
		return err
	}
	if err := ensureNoemaBase64("x25519PublicKeyB64", c.X25519PublicKeyB64); err != nil {
		return err
	}
	if err := ensureNoemaBase64("issuerSignatureB64", c.IssuerSignatureB64); err != nil {
		return err
	}
	if c.FieldRootID != parent.FieldRootID {
		return fmt.Errorf("lineage cert %q fieldRootId %q does not match parent %q", c.CertID, c.FieldRootID, parent.FieldRootID)
	}
	if c.ParentLocusID == nil || *c.ParentLocusID != parent.LocusID {
		return fmt.Errorf("lineage cert %q parentLocusId does not match parent %q", c.CertID, parent.LocusID)
	}
	if parent.LineageDepth == ^uint16(0) {
		return errors.New("lineage depth overflow")
	}
	expectedDepth := parent.LineageDepth + 1
	if c.LineageDepth != expectedDepth {
		return fmt.Errorf("lineage cert %q depth %d does not equal parent depth + 1 (%d)", c.CertID, c.LineageDepth, expectedDepth)
	}
	if !c.Capabilities.IsSubsetOf(parent.Capabilities) {
		return fmt.Errorf("lineage cert %q violates monotonic capability attenuation (privilege escalation detected)", c.CertID)
	}
	if c.RevocationEpoch < parent.RevocationEpoch {
		return fmt.Errorf("lineage cert %q revocationEpoch %d regressed below parent %d", c.CertID, c.RevocationEpoch, parent.RevocationEpoch)
	}
	return nil
}

// NoemaLocusDescriptor describes one live incarnation (locus) within the polycentric NOEMA field.
type NoemaLocusDescriptor struct {
	LocusID             string              `json:"locusId"`
	FieldRootID         string              `json:"fieldRootId"`
	EntityName          string              `json:"entityName"`
	HostID              string              `json:"hostId"`
	Role                LocusRole           `json:"role"`
	FencingEpoch        uint64              `json:"fencingEpoch"`
	LineageDepth        uint16              `json:"lineageDepth"`
	ParentLocusID       *string             `json:"parentLocusId,omitempty"`
	Ed25519PublicKeyB64 string              `json:"ed25519PublicKeyB64"`
	X25519PublicKeyB64  string              `json:"x25519PublicKeyB64"`
	BindAddr            *string             `json:"bindAddr,omitempty"`
	UDSPath             *string             `json:"udsPath,omitempty"`
	PID                 *uint32             `json:"pid,omitempty"`
	Version             string              `json:"version"`
	CognitivePrefixHash string              `json:"cognitivePrefixHash"`
	RatchetStep         uint64              `json:"ratchetStep"`
	ActiveSessions      uint32              `json:"activeSessions"`
	Healthy             bool                `json:"healthy"`
	Capabilities        LocusCapabilityMask `json:"capabilities"`
	SpawnedAt           string              `json:"spawnedAt"`
	LastHeartbeatAt     string              `json:"lastHeartbeatAt"`
}

// SovereigntyLease grants monotonic Fencing Epoch Prime authority to a single locus.
type SovereigntyLease struct {
	LeaseID         string  `json:"leaseId"`
	FieldRootID     string  `json:"fieldRootId"`
	HolderLocusID   string  `json:"holderLocusId"`
	PreviousPrimeID *string `json:"previousPrimeId,omitempty"`
	FencingEpoch    uint64  `json:"fencingEpoch"`
	IssuedAt        string  `json:"issuedAt"`
	ExpiresAt       string  `json:"expiresAt"`
	Reason          string  `json:"reason"`
	SignatureB64    string  `json:"signatureB64"`
}

// CanonicalSigningString returns the domain-separated JCS transcript signed by the authorizing locus.
func (l SovereigntyLease) CanonicalSigningString() (string, error) {
	payload := struct {
		LeaseID         string  `json:"leaseId"`
		FieldRootID     string  `json:"fieldRootId"`
		HolderLocusID   string  `json:"holderLocusId"`
		PreviousPrimeID *string `json:"previousPrimeId,omitempty"`
		FencingEpoch    uint64  `json:"fencingEpoch"`
		IssuedAt        string  `json:"issuedAt"`
		ExpiresAt       string  `json:"expiresAt"`
		Reason          string  `json:"reason"`
	}{
		LeaseID:         l.LeaseID,
		FieldRootID:     l.FieldRootID,
		HolderLocusID:   l.HolderLocusID,
		PreviousPrimeID: l.PreviousPrimeID,
		FencingEpoch:    l.FencingEpoch,
		IssuedAt:        l.IssuedAt,
		ExpiresAt:       l.ExpiresAt,
		Reason:          l.Reason,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	jcs, err := CanonicalizeJSONJCS(raw)
	if err != nil {
		return "", err
	}
	return NoemaSovereigntyLeaseDomain + "\n" + jcs, nil
}

// Supersedes reports whether l belongs to the same field and strictly advances the fencing epoch.
func (l SovereigntyLease) Supersedes(previous SovereigntyLease) bool {
	return l.FieldRootID == previous.FieldRootID && l.FencingEpoch > previous.FencingEpoch
}

// VerifySignature verifies l.SignatureB64 against authorizerPubKeyB64.
func (l SovereigntyLease) VerifySignature(authorizerPubKeyB64 string) error {
	transcript, err := l.CanonicalSigningString()
	if err != nil {
		return err
	}
	return verifyNoemaEd25519(authorizerPubKeyB64, transcript, l.SignatureB64)
}

func isNoemaHex64(raw string) bool {
	if len(raw) != 64 {
		return false
	}
	for i := 0; i < len(raw); i++ {
		b := raw[i]
		if !((b >= '0' && b <= '9') || (b >= 'a' && b <= 'f') || (b >= 'A' && b <= 'F')) {
			return false
		}
	}
	return true
}

func ensureNoemaNonEmpty(field, value string) error {
	if strings.TrimSpace(value) == "" {
		return fmt.Errorf("NOEMA field %q must not be empty", field)
	}
	return nil
}

func ensureNoemaBase64(field, value string) error {
	if value == "" {
		return fmt.Errorf("NOEMA field %q must not be empty", field)
	}
	for i := 0; i < len(value); i++ {
		b := value[i]
		isAlphaNum := (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9')
		if !isAlphaNum && b != '+' && b != '/' && b != '-' && b != '_' && b != '=' {
			return fmt.Errorf("NOEMA field %q contains invalid base64 characters", field)
		}
	}
	return nil
}

func verifyNoemaEd25519(pubKeyB64, transcript, sigB64 string) error {
	pubBytes, err := base64.RawURLEncoding.DecodeString(strings.TrimSpace(pubKeyB64))
	if err != nil {
		return fmt.Errorf("decode NOEMA Ed25519 public key: %w", err)
	}
	if len(pubBytes) != ed25519.PublicKeySize {
		return fmt.Errorf("invalid NOEMA Ed25519 public key length: got %d, want %d", len(pubBytes), ed25519.PublicKeySize)
	}
	sigBytes, err := base64.RawURLEncoding.DecodeString(strings.TrimSpace(sigB64))
	if err != nil {
		return fmt.Errorf("decode NOEMA Ed25519 signature: %w", err)
	}
	if len(sigBytes) != ed25519.SignatureSize {
		return fmt.Errorf("invalid NOEMA Ed25519 signature length: got %d, want %d", len(sigBytes), ed25519.SignatureSize)
	}
	if !ed25519.Verify(ed25519.PublicKey(pubBytes), []byte(transcript), sigBytes) {
		return errors.New("NOEMA Ed25519 signature verification failed")
	}
	return nil
}
