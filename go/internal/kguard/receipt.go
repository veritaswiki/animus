package kguard

import (
	"crypto/ed25519"
	"crypto/hmac"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

type ReceiptAuthority struct {
	hmacKey        []byte
	identity       *crypto.DeviceIdentity
	ed25519PubKeys map[string]string
}

func NewReceiptAuthority(hmacKey []byte, id *crypto.DeviceIdentity) *ReceiptAuthority {
	var keyCopy []byte
	if len(hmacKey) > 0 {
		keyCopy = make([]byte, len(hmacKey))
		copy(keyCopy, hmacKey)
	}
	pubKeys := make(map[string]string)
	if id != nil {
		pubKeys[""] = id.PublicKeyB64URL()
	}
	return &ReceiptAuthority{
		hmacKey:        keyCopy,
		identity:       id,
		ed25519PubKeys: pubKeys,
	}
}

func (a *ReceiptAuthority) RegisterEd25519PublicKey(keyID, pubKeyB64URL string) {
	if a.ed25519PubKeys == nil {
		a.ed25519PubKeys = make(map[string]string)
	}
	a.ed25519PubKeys[strings.TrimSpace(keyID)] = strings.TrimSpace(pubKeyB64URL)
}

func HMACSHA256Hex(key, message []byte) string {
	mac := hmac.New(sha256.New, key)
	_, _ = mac.Write(message)
	return hex.EncodeToString(mac.Sum(nil))
}

func CanonicalReceiptBody(r GateReceipt) (string, error) {
	passed := r.PassedPresets
	if passed == nil {
		passed = []string{}
	}
	failed := r.FailedPresets
	if failed == nil {
		failed = []string{}
	}
	payload := map[string]any{
		"algorithm":     string(r.Algorithm),
		"baseCommit":    r.BaseCommit,
		"failedPresets": failed,
		"nonce":         r.Nonce,
		"passedPresets": passed,
		"repo":          r.Repo,
		"taskId":        r.TaskID,
	}
	return crypto.CanonicalizeValue(payload)
}

func ComputeReceiptDigestHex(r GateReceipt) (string, error) {
	body, err := CanonicalReceiptBody(r)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256([]byte(body))
	return hex.EncodeToString(sum[:]), nil
}

func ReceiptSigningMessage(digestHex, canonicalBody string) string {
	return KGuardReceiptDomain + digestHex + "\n" + canonicalBody
}

func SignGateReceiptHMAC(r *GateReceipt, hmacKey []byte) error {
	if r == nil || len(hmacKey) == 0 {
		return errors.New(DenyReceiptMissingFields + ": receipt and HMAC key are required")
	}
	r.Algorithm = ReceiptAlgorithmHMACSHA256
	body, err := CanonicalReceiptBody(*r)
	if err != nil {
		return err
	}
	sum := sha256.Sum256([]byte(body))
	digest := hex.EncodeToString(sum[:])
	msg := ReceiptSigningMessage(digest, body)
	r.CanonicalDigestHex = digest
	r.SignatureHex = HMACSHA256Hex(hmacKey, []byte(msg))
	return nil
}

func VerifyGateReceiptHMAC(r GateReceipt, hmacKey []byte) GateVerdict {
	if len(hmacKey) == 0 ||
		strings.TrimSpace(r.TaskID) == "" ||
		strings.TrimSpace(r.Repo) == "" ||
		strings.TrimSpace(r.BaseCommit) == "" ||
		strings.TrimSpace(r.Nonce) == "" ||
		strings.TrimSpace(r.CanonicalDigestHex) == "" ||
		strings.TrimSpace(r.SignatureHex) == "" {
		return DenyVerdict(
			DenyReceiptMissingFields,
			"gate receipt or HMAC key is missing required fields",
		)
	}
	if r.Algorithm != ReceiptAlgorithmHMACSHA256 {
		return DenyVerdict(
			DenyReceiptUnsupportedAlgorithm,
			fmt.Sprintf("unsupported receipt algorithm '%s'", r.Algorithm),
		)
	}
	if len(r.FailedPresets) > 0 {
		return DenyVerdict(
			DenyReceiptFailedPresets,
			fmt.Sprintf("gate receipt contains %d failed preset(s)", len(r.FailedPresets)),
		)
	}
	if len(r.PassedPresets) == 0 {
		return DenyVerdict(
			DenyReceiptNoPassedPresets,
			"gate receipt must include at least one passed preset",
		)
	}
	body, err := CanonicalReceiptBody(r)
	if err != nil {
		return DenyVerdict(DenyMalformedInput, err.Error())
	}
	sum := sha256.Sum256([]byte(body))
	expectedDigest := hex.EncodeToString(sum[:])
	if subtle.ConstantTimeCompare([]byte(expectedDigest), []byte(strings.TrimSpace(r.CanonicalDigestHex))) != 1 {
		return DenyVerdict(DenyReceiptDigestMismatch, "gate receipt canonical digest mismatch")
	}
	msg := ReceiptSigningMessage(expectedDigest, body)
	expectedSig := HMACSHA256Hex(hmacKey, []byte(msg))
	if subtle.ConstantTimeCompare([]byte(expectedSig), []byte(strings.TrimSpace(r.SignatureHex))) != 1 {
		return DenyVerdict(DenyInvalidReceiptSignature, "gate receipt HMAC-SHA256 signature verification failed")
	}
	return AllowVerdict()
}

func SignGateReceiptEd25519(r *GateReceipt, id *crypto.DeviceIdentity) error {
	if r == nil || id == nil {
		return errors.New(DenyReceiptMissingFields + ": receipt and Ed25519 identity are required")
	}
	r.Algorithm = ReceiptAlgorithmEd25519
	body, err := CanonicalReceiptBody(*r)
	if err != nil {
		return err
	}
	sum := sha256.Sum256([]byte(body))
	digest := hex.EncodeToString(sum[:])
	msg := ReceiptSigningMessage(digest, body)
	sigB64, err := id.SignB64URL([]byte(msg))
	if err != nil {
		return err
	}
	sigBytes, err := base64.RawURLEncoding.DecodeString(sigB64)
	if err != nil || len(sigBytes) != ed25519.SignatureSize {
		return errors.New(DenyInvalidReceiptSignature + ": malformed Ed25519 signature encoding")
	}
	r.CanonicalDigestHex = digest
	r.SignatureHex = hex.EncodeToString(sigBytes)
	r.PublicKeyB64URL = id.PublicKeyB64URL()
	return nil
}

func VerifyGateReceiptEd25519(r GateReceipt, pubKeyB64URL string) GateVerdict {
	if strings.TrimSpace(pubKeyB64URL) == "" ||
		strings.TrimSpace(r.TaskID) == "" ||
		strings.TrimSpace(r.Repo) == "" ||
		strings.TrimSpace(r.BaseCommit) == "" ||
		strings.TrimSpace(r.Nonce) == "" ||
		strings.TrimSpace(r.CanonicalDigestHex) == "" ||
		strings.TrimSpace(r.SignatureHex) == "" {
		return DenyVerdict(
			DenyReceiptMissingFields,
			"gate receipt or Ed25519 public key is missing required fields",
		)
	}
	if r.Algorithm != ReceiptAlgorithmEd25519 {
		return DenyVerdict(
			DenyReceiptUnsupportedAlgorithm,
			fmt.Sprintf("unsupported receipt algorithm '%s'", r.Algorithm),
		)
	}
	if len(r.FailedPresets) > 0 {
		return DenyVerdict(
			DenyReceiptFailedPresets,
			fmt.Sprintf("gate receipt contains %d failed preset(s)", len(r.FailedPresets)),
		)
	}
	if len(r.PassedPresets) == 0 {
		return DenyVerdict(
			DenyReceiptNoPassedPresets,
			"gate receipt must include at least one passed preset",
		)
	}
	body, err := CanonicalReceiptBody(r)
	if err != nil {
		return DenyVerdict(DenyMalformedInput, err.Error())
	}
	sum := sha256.Sum256([]byte(body))
	expectedDigest := hex.EncodeToString(sum[:])
	if subtle.ConstantTimeCompare([]byte(expectedDigest), []byte(strings.TrimSpace(r.CanonicalDigestHex))) != 1 {
		return DenyVerdict(DenyReceiptDigestMismatch, "gate receipt canonical digest mismatch")
	}
	sigBytes, err := hex.DecodeString(strings.TrimSpace(r.SignatureHex))
	if err != nil || len(sigBytes) != ed25519.SignatureSize {
		return DenyVerdict(DenyInvalidReceiptSignature, "gate receipt Ed25519 signature hex is invalid")
	}
	sigB64 := base64.RawURLEncoding.EncodeToString(sigBytes)
	msg := ReceiptSigningMessage(expectedDigest, body)
	if err := crypto.VerifyB64URL(strings.TrimSpace(pubKeyB64URL), []byte(msg), sigB64); err != nil {
		return DenyVerdict(DenyInvalidReceiptSignature, "gate receipt Ed25519 signature verification failed")
	}
	return AllowVerdict()
}

func (a *ReceiptAuthority) SignHMAC(r *GateReceipt) error {
	if a == nil {
		return errors.New(DenyReceiptMissingFields + ": receipt authority is nil")
	}
	return SignGateReceiptHMAC(r, a.hmacKey)
}

func (a *ReceiptAuthority) SignEd25519(r *GateReceipt) error {
	if a == nil {
		return errors.New(DenyReceiptMissingFields + ": receipt authority is nil")
	}
	return SignGateReceiptEd25519(r, a.identity)
}

func (a *ReceiptAuthority) Verify(r GateReceipt) GateVerdict {
	if a == nil {
		return DenyVerdict(DenyInvalidReceiptSignature, "missing receipt verification authority")
	}
	switch r.Algorithm {
	case ReceiptAlgorithmHMACSHA256:
		return VerifyGateReceiptHMAC(r, a.hmacKey)
	case ReceiptAlgorithmEd25519:
		pub := a.ed25519PubKeys[strings.TrimSpace(r.TaskID)]
		if pub == "" {
			pub = a.ed25519PubKeys[""]
		}
		if pub == "" && a.identity != nil {
			pub = a.identity.PublicKeyB64URL()
		}
		return VerifyGateReceiptEd25519(r, pub)
	default:
		return DenyVerdict(
			DenyReceiptUnsupportedAlgorithm,
			fmt.Sprintf("unsupported receipt algorithm '%s'", r.Algorithm),
		)
	}
}
