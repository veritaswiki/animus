package protocol

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strconv"
	"strings"
	"unicode/utf16"
)

// ApprovalAttestationDomain is the exact domain separation prefix signed across Rust, Go, and TS:
// `animus-approval-attestation-v1\n<RFC8785-JCS(payload)>`.
const ApprovalAttestationDomain = "animus-approval-attestation-v1\n"

// SHA256Hex returns the canonical 64-character lowercase hexadecimal SHA-256 digest.
func SHA256Hex(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

// CanonicalJCS serializes HubApprovalAttestationPayload via RFC 8785 JCS.
func (p HubApprovalAttestationPayload) CanonicalJCS() (string, error) {
	raw, err := json.Marshal(p)
	if err != nil {
		return "", err
	}
	return CanonicalizeJSONJCS(raw)
}

// CanonicalSigningString returns `animus-approval-attestation-v1\n<JCS(payload)>`.
func (p HubApprovalAttestationPayload) CanonicalSigningString() (string, error) {
	jcs, err := p.CanonicalJCS()
	if err != nil {
		return "", err
	}
	return ApprovalAttestationDomain + jcs, nil
}

// CanonicalJCSPayload returns the RFC 8785 JCS string of the attestation's payload.
func (a HubApprovalAttestation) CanonicalJCSPayload() (string, error) {
	return a.Payload.CanonicalJCS()
}

// CanonicalSigningBytes returns the UTF-8 signing transcript bytes covered by Ed25519 signature.
func (a HubApprovalAttestation) CanonicalSigningBytes() ([]byte, error) {
	s, err := a.Payload.CanonicalSigningString()
	if err != nil {
		return nil, err
	}
	return []byte(s), nil
}

// VerifyApprovalAttestation verifies an Ed25519 (alg: "EdDSA") HubApprovalAttestation against
// a raw base64url-encoded (no padding) 32-byte Ed25519 public key.
func VerifyApprovalAttestation(att HubApprovalAttestation, pubKeyB64URL string) error {
	if att.Alg != "EdDSA" {
		return fmt.Errorf("unsupported attestation algorithm %q: expected EdDSA", att.Alg)
	}
	pubBytes, err := base64.RawURLEncoding.DecodeString(strings.TrimSpace(pubKeyB64URL))
	if err != nil {
		return fmt.Errorf("decode Ed25519 public key: %w", err)
	}
	if len(pubBytes) != ed25519.PublicKeySize {
		return fmt.Errorf("invalid Ed25519 public key length: got %d, want %d", len(pubBytes), ed25519.PublicKeySize)
	}
	sigBytes, err := base64.RawURLEncoding.DecodeString(strings.TrimSpace(att.Signature))
	if err != nil {
		return fmt.Errorf("decode Ed25519 signature: %w", err)
	}
	if len(sigBytes) != ed25519.SignatureSize {
		return fmt.Errorf("invalid Ed25519 signature length: got %d, want %d", len(sigBytes), ed25519.SignatureSize)
	}
	transcript, err := att.CanonicalSigningBytes()
	if err != nil {
		return fmt.Errorf("canonicalize attestation payload: %w", err)
	}
	if !ed25519.Verify(ed25519.PublicKey(pubBytes), transcript, sigBytes) {
		return errors.New("Ed25519 attestation signature verification failed")
	}
	return nil
}

// CanonicalizeJSONJCS parses raw JSON bytes and emits deterministic RFC 8785 JCS output:
// object keys sorted recursively by UTF-16 code unit sequence, `-0.0` normalized to `0`,
// and compact JSON with no insignificant whitespace or HTML escaping.
func CanonicalizeJSONJCS(raw []byte) (string, error) {
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	var v any
	if err := dec.Decode(&v); err != nil {
		return "", err
	}
	var b strings.Builder
	if err := writeJCSValue(v, &b); err != nil {
		return "", err
	}
	return b.String(), nil
}

func writeJCSValue(v any, out *strings.Builder) error {
	switch val := v.(type) {
	case nil:
		out.WriteString("null")
	case bool:
		if val {
			out.WriteString("true")
		} else {
			out.WriteString("false")
		}
	case json.Number:
		return writeJCSNumber(val, out)
	case float64:
		if val == 0 {
			out.WriteByte('0')
		} else {
			out.WriteString(strconv.FormatFloat(val, 'g', -1, 64))
		}
	case string:
		writeJCSString(val, out)
	case []any:
		out.WriteByte('[')
		for i, item := range val {
			if i > 0 {
				out.WriteByte(',')
			}
			if err := writeJCSValue(item, out); err != nil {
				return err
			}
		}
		out.WriteByte(']')
	case map[string]any:
		out.WriteByte('{')
		keys := make([]string, 0, len(val))
		for k := range val {
			keys = append(keys, k)
		}
		sort.Slice(keys, func(i, j int) bool {
			return lessUTF16(keys[i], keys[j])
		})
		for i, k := range keys {
			if i > 0 {
				out.WriteByte(',')
			}
			writeJCSString(k, out)
			out.WriteByte(':')
			if err := writeJCSValue(val[k], out); err != nil {
				return err
			}
		}
		out.WriteByte('}')
	default:
		return fmt.Errorf("unsupported JSON value type %T for JCS", v)
	}
	return nil
}

func writeJCSNumber(n json.Number, out *strings.Builder) error {
	raw := string(n)
	if !strings.ContainsAny(raw, ".eE") {
		if i, err := strconv.ParseInt(raw, 10, 64); err == nil {
			out.WriteString(strconv.FormatInt(i, 10))
			return nil
		}
		if u, err := strconv.ParseUint(raw, 10, 64); err == nil {
			out.WriteString(strconv.FormatUint(u, 10))
			return nil
		}
	}
	f, err := strconv.ParseFloat(raw, 64)
	if err != nil {
		return err
	}
	if f == 0 {
		out.WriteByte('0')
		return nil
	}
	out.WriteString(strconv.FormatFloat(f, 'f', -1, 64))
	return nil
}

func writeJCSString(s string, out *strings.Builder) {
	out.WriteByte('"')
	for _, r := range s {
		switch r {
		case '"':
			out.WriteString(`\"`)
		case '\\':
			out.WriteString(`\\`)
		case '\b':
			out.WriteString(`\b`)
		case '\f':
			out.WriteString(`\f`)
		case '\n':
			out.WriteString(`\n`)
		case '\r':
			out.WriteString(`\r`)
		case '\t':
			out.WriteString(`\t`)
		default:
			if r >= 0 && r < 0x20 {
				fmt.Fprintf(out, `\u%04x`, r)
			} else {
				out.WriteRune(r)
			}
		}
	}
	out.WriteByte('"')
}

// lessUTF16 compares strings by UTF-16 code unit sequence per RFC 8785 Section 3.2.3.
func lessUTF16(a, b string) bool {
	ua := utf16.Encode([]rune(a))
	ub := utf16.Encode([]rune(b))
	n := len(ua)
	if len(ub) < n {
		n = len(ub)
	}
	for i := 0; i < n; i++ {
		if ua[i] != ub[i] {
			return ua[i] < ub[i]
		}
	}
	return len(ua) < len(ub)
}
