package protocol

import (
	"encoding/json"
	"errors"
	"fmt"
)

// --- NOEMA-CIPHER v1 (NSRP) Wire Contracts (crates/animus-protocol/src/noema/cipher.rs) ---

// NoemaHandshakeInit is the initiator message for a mutual ephemeral X25519 + Ed25519 NSRP handshake.
type NoemaHandshakeInit struct {
	Protocol              string             `json:"protocol"`
	SessionID             string             `json:"sessionId"`
	FieldRootID           string             `json:"fieldRootId"`
	InitiatorLocusID      string             `json:"initiatorLocusId"`
	ResponderLocusID      string             `json:"responderLocusId"`
	FencingEpoch          uint64             `json:"fencingEpoch"`
	CognitivePrefixHash   string             `json:"cognitivePrefixHash"`
	EphemeralX25519PkB64  string             `json:"ephemeralX25519PkB64"`
	HybridPqKemSlot       *string            `json:"hybridPqKemSlot,omitempty"`
	InitiatorLineageChain []LocusLineageCert `json:"initiatorLineageChain"`
	NonceB64              string             `json:"nonceB64"`
	SignatureB64          string             `json:"signatureB64"`
}

// CanonicalSigningString returns the domain-separated JCS transcript signed by the initiator's Ed25519 key.
func (h NoemaHandshakeInit) CanonicalSigningString() (string, error) {
	certIDs := make([]string, len(h.InitiatorLineageChain))
	for i, c := range h.InitiatorLineageChain {
		certIDs[i] = c.CertID
	}
	payload := struct {
		Protocol                string   `json:"protocol"`
		SessionID               string   `json:"sessionId"`
		FieldRootID             string   `json:"fieldRootId"`
		InitiatorLocusID        string   `json:"initiatorLocusId"`
		ResponderLocusID        string   `json:"responderLocusId"`
		FencingEpoch            uint64   `json:"fencingEpoch"`
		CognitivePrefixHash     string   `json:"cognitivePrefixHash"`
		EphemeralX25519PkB64    string   `json:"ephemeralX25519PkB64"`
		HybridPqKemSlot         *string  `json:"hybridPqKemSlot,omitempty"`
		InitiatorLineageCertIDs []string `json:"initiatorLineageCertIds"`
		NonceB64                string   `json:"nonceB64"`
	}{
		Protocol:                h.Protocol,
		SessionID:               h.SessionID,
		FieldRootID:             h.FieldRootID,
		InitiatorLocusID:        h.InitiatorLocusID,
		ResponderLocusID:        h.ResponderLocusID,
		FencingEpoch:            h.FencingEpoch,
		CognitivePrefixHash:     h.CognitivePrefixHash,
		EphemeralX25519PkB64:    h.EphemeralX25519PkB64,
		HybridPqKemSlot:         h.HybridPqKemSlot,
		InitiatorLineageCertIDs: certIDs,
		NonceB64:                h.NonceB64,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	jcs, err := CanonicalizeJSONJCS(raw)
	if err != nil {
		return "", err
	}
	return NoemaHandshakeInitDomain + "\n" + jcs, nil
}

// ValidateHeader validates protocol version, required identifiers, base64 fields, and 64-hex prefix hash.
func (h NoemaHandshakeInit) ValidateHeader() error {
	if h.Protocol != NoemaCipherProtocol {
		return fmt.Errorf("unsupported NOEMA handshake protocol %q: expected %q", h.Protocol, NoemaCipherProtocol)
	}
	if err := ensureNoemaNonEmpty("sessionId", h.SessionID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("fieldRootId", h.FieldRootID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("initiatorLocusId", h.InitiatorLocusID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("responderLocusId", h.ResponderLocusID); err != nil {
		return err
	}
	if !isNoemaHex64(h.CognitivePrefixHash) {
		return errors.New("NOEMA handshake cognitivePrefixHash must be a 64-character hex digest")
	}
	if err := ensureNoemaBase64("ephemeralX25519PkB64", h.EphemeralX25519PkB64); err != nil {
		return err
	}
	if err := ensureNoemaBase64("nonceB64", h.NonceB64); err != nil {
		return err
	}
	return ensureNoemaBase64("signatureB64", h.SignatureB64)
}

// VerifySignature verifies h.SignatureB64 against initiatorPubKeyB64.
func (h NoemaHandshakeInit) VerifySignature(initiatorPubKeyB64 string) error {
	transcript, err := h.CanonicalSigningString()
	if err != nil {
		return err
	}
	return verifyNoemaEd25519(initiatorPubKeyB64, transcript, h.SignatureB64)
}

// NoemaHandshakeAck is the responder acknowledgement completing the mutual NSRP handshake.
type NoemaHandshakeAck struct {
	Protocol              string             `json:"protocol"`
	SessionID             string             `json:"sessionId"`
	FieldRootID           string             `json:"fieldRootId"`
	ResponderLocusID      string             `json:"responderLocusId"`
	InitiatorLocusID      string             `json:"initiatorLocusId"`
	FencingEpoch          uint64             `json:"fencingEpoch"`
	CognitivePrefixHash   string             `json:"cognitivePrefixHash"`
	EphemeralX25519PkB64  string             `json:"ephemeralX25519PkB64"`
	HybridPqKemSlot       *string            `json:"hybridPqKemSlot,omitempty"`
	ResponderLineageChain []LocusLineageCert `json:"responderLineageChain"`
	TranscriptHashHex     string             `json:"transcriptHashHex"`
	SignatureB64          string             `json:"signatureB64"`
}

// CanonicalSigningString returns the domain-separated JCS transcript signed by the responder's Ed25519 key.
func (h NoemaHandshakeAck) CanonicalSigningString() (string, error) {
	certIDs := make([]string, len(h.ResponderLineageChain))
	for i, c := range h.ResponderLineageChain {
		certIDs[i] = c.CertID
	}
	payload := struct {
		Protocol                string   `json:"protocol"`
		SessionID               string   `json:"sessionId"`
		FieldRootID             string   `json:"fieldRootId"`
		ResponderLocusID        string   `json:"responderLocusId"`
		InitiatorLocusID        string   `json:"initiatorLocusId"`
		FencingEpoch            uint64   `json:"fencingEpoch"`
		CognitivePrefixHash     string   `json:"cognitivePrefixHash"`
		EphemeralX25519PkB64    string   `json:"ephemeralX25519PkB64"`
		HybridPqKemSlot         *string  `json:"hybridPqKemSlot,omitempty"`
		ResponderLineageCertIDs []string `json:"responderLineageCertIds"`
		TranscriptHashHex       string   `json:"transcriptHashHex"`
	}{
		Protocol:                h.Protocol,
		SessionID:               h.SessionID,
		FieldRootID:             h.FieldRootID,
		ResponderLocusID:        h.ResponderLocusID,
		InitiatorLocusID:        h.InitiatorLocusID,
		FencingEpoch:            h.FencingEpoch,
		CognitivePrefixHash:     h.CognitivePrefixHash,
		EphemeralX25519PkB64:    h.EphemeralX25519PkB64,
		HybridPqKemSlot:         h.HybridPqKemSlot,
		ResponderLineageCertIDs: certIDs,
		TranscriptHashHex:       h.TranscriptHashHex,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	jcs, err := CanonicalizeJSONJCS(raw)
	if err != nil {
		return "", err
	}
	return NoemaHandshakeAckDomain + "\n" + jcs, nil
}

// ValidateHeader validates protocol version, required identifiers, transcript digest, and base64 fields.
func (h NoemaHandshakeAck) ValidateHeader() error {
	if h.Protocol != NoemaCipherProtocol {
		return fmt.Errorf("unsupported NOEMA handshake ack protocol %q: expected %q", h.Protocol, NoemaCipherProtocol)
	}
	if err := ensureNoemaNonEmpty("sessionId", h.SessionID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("fieldRootId", h.FieldRootID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("responderLocusId", h.ResponderLocusID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("initiatorLocusId", h.InitiatorLocusID); err != nil {
		return err
	}
	if !isNoemaHex64(h.CognitivePrefixHash) {
		return errors.New("NOEMA handshake ack cognitivePrefixHash must be a 64-character hex digest")
	}
	if !isNoemaHex64(h.TranscriptHashHex) {
		return errors.New("NOEMA handshake ack transcriptHashHex must be a 64-character hex digest")
	}
	if err := ensureNoemaBase64("ephemeralX25519PkB64", h.EphemeralX25519PkB64); err != nil {
		return err
	}
	return ensureNoemaBase64("signatureB64", h.SignatureB64)
}

// VerifySignature verifies h.SignatureB64 against responderPubKeyB64.
func (h NoemaHandshakeAck) VerifySignature(responderPubKeyB64 string) error {
	transcript, err := h.CanonicalSigningString()
	if err != nil {
		return err
	}
	return verifyNoemaEd25519(responderPubKeyB64, transcript, h.SignatureB64)
}

// NoemaSealedEnvelope represents a relay-blind NOEMA-CIPHER v1 ChaCha20-Poly1305 cognitive envelope.
type NoemaSealedEnvelope struct {
	Protocol            string  `json:"protocol"`
	EnvelopeID          string  `json:"envelopeId"`
	FieldRootID         string  `json:"fieldRootId"`
	SessionID           string  `json:"sessionId"`
	SenderLocusID       string  `json:"senderLocusId"`
	ReceiverLocusID     string  `json:"receiverLocusId"`
	FencingEpoch        uint64  `json:"fencingEpoch"`
	RatchetStep         uint64  `json:"ratchetStep"`
	DhRatchetPkB64      *string `json:"dhRatchetPkB64,omitempty"`
	CognitivePrefixHash string  `json:"cognitivePrefixHash"`
	TaskLineageHash     string  `json:"taskLineageHash"`
	NonceB64            string  `json:"nonceB64"`
	CiphertextB64       string  `json:"ciphertextB64"`
	AADDigestHex        string  `json:"aadDigestHex"`
	SentAt              string  `json:"sentAt"`
}

// ComputeAADCanonical emits the deterministic domain-separated JCS AAD authenticated by ChaCha20-Poly1305.
func (e NoemaSealedEnvelope) ComputeAADCanonical() (string, error) {
	payload := struct {
		Protocol            string  `json:"protocol"`
		EnvelopeID          string  `json:"envelopeId"`
		FieldRootID         string  `json:"fieldRootId"`
		SessionID           string  `json:"sessionId"`
		SenderLocusID       string  `json:"senderLocusId"`
		ReceiverLocusID     string  `json:"receiverLocusId"`
		FencingEpoch        uint64  `json:"fencingEpoch"`
		RatchetStep         uint64  `json:"ratchetStep"`
		DhRatchetPkB64      *string `json:"dhRatchetPkB64,omitempty"`
		CognitivePrefixHash string  `json:"cognitivePrefixHash"`
		TaskLineageHash     string  `json:"taskLineageHash"`
		SentAt              string  `json:"sentAt"`
	}{
		Protocol:            e.Protocol,
		EnvelopeID:          e.EnvelopeID,
		FieldRootID:         e.FieldRootID,
		SessionID:           e.SessionID,
		SenderLocusID:       e.SenderLocusID,
		ReceiverLocusID:     e.ReceiverLocusID,
		FencingEpoch:        e.FencingEpoch,
		RatchetStep:         e.RatchetStep,
		DhRatchetPkB64:      e.DhRatchetPkB64,
		CognitivePrefixHash: e.CognitivePrefixHash,
		TaskLineageHash:     e.TaskLineageHash,
		SentAt:              e.SentAt,
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	jcs, err := CanonicalizeJSONJCS(raw)
	if err != nil {
		return "", err
	}
	return NoemaEnvelopeAADDomain + "\n" + jcs, nil
}

// ComputeAADDigestHex returns the lowercase SHA-256 hex digest over ComputeAADCanonical().
func (e NoemaSealedEnvelope) ComputeAADDigestHex() (string, error) {
	aad, err := e.ComputeAADCanonical()
	if err != nil {
		return "", err
	}
	return SHA256Hex([]byte(aad)), nil
}

// ValidateHeader validates protocol version, required identifiers, nonce/ciphertext presence,
// and strict 64-hex cognitivePrefixHash + aadDigestHex matching Rust validate_envelope_header.
func (e NoemaSealedEnvelope) ValidateHeader() error {
	if e.Protocol != NoemaCipherProtocol {
		return fmt.Errorf("unsupported NOEMA envelope protocol %q: expected %q", e.Protocol, NoemaCipherProtocol)
	}
	if err := ensureNoemaNonEmpty("envelopeId", e.EnvelopeID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("fieldRootId", e.FieldRootID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("sessionId", e.SessionID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("senderLocusId", e.SenderLocusID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("receiverLocusId", e.ReceiverLocusID); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("taskLineageHash", e.TaskLineageHash); err != nil {
		return err
	}
	if err := ensureNoemaNonEmpty("sentAt", e.SentAt); err != nil {
		return err
	}
	if err := ensureNoemaBase64("nonceB64", e.NonceB64); err != nil {
		return err
	}
	if err := ensureNoemaBase64("ciphertextB64", e.CiphertextB64); err != nil {
		return err
	}
	if e.DhRatchetPkB64 != nil {
		if err := ensureNoemaBase64("dhRatchetPkB64", *e.DhRatchetPkB64); err != nil {
			return err
		}
	}
	if !isNoemaHex64(e.CognitivePrefixHash) {
		return errors.New("NOEMA envelope cognitivePrefixHash must be a 64-character hex digest")
	}
	if !isNoemaHex64(e.AADDigestHex) {
		return errors.New("NOEMA envelope aadDigestHex must be a 64-character hex digest")
	}
	return nil
}

// NoemaEnvelopeAck mirrors POST /api/v1/noema/envelopes response body.
type NoemaEnvelopeAck struct {
	EnvelopeID       string  `json:"envelopeId"`
	Accepted         bool    `json:"accepted"`
	ReceiverLocusID  string  `json:"receiverLocusId"`
	FencingEpoch     uint64  `json:"fencingEpoch"`
	RatchetStep      uint64  `json:"ratchetStep"`
	RelayBlind       bool    `json:"relayBlind"`
	DecryptedSummary *string `json:"decryptedSummary,omitempty"`
}
