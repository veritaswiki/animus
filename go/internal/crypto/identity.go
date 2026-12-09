package crypto

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

const (
	identityFileName   = "identity.ed25519"
	defaultClockSkew   = int64(30)
	defaultReplayLimit = 4096
)

var (
	ErrSymlinkRejected       = errors.New("identity: symlink rejected")
	ErrInsecurePermissions   = errors.New("identity: insecure file or directory permissions")
	ErrInvalidSeedLength     = errors.New("identity: seed must be 32 bytes")
	ErrIdentityClosed        = errors.New("identity: key closed")
	ErrInvalidSignature      = errors.New("identity: invalid signature")
	ErrInvalidJWTFormat      = errors.New("jwt: invalid token format")
	ErrInvalidJWTHeader      = errors.New("jwt: invalid header")
	ErrInvalidJWTClaims      = errors.New("jwt: invalid claims")
	ErrJWTExpired            = errors.New("jwt: token expired")
	ErrJWTAudienceMismatch   = errors.New("jwt: audience mismatch")
	ErrJWTBodyDigestMismatch = errors.New("jwt: body sha256 mismatch")
	ErrReplayDetected        = errors.New("jwt: jti replay detected")
)

type DeviceIdentity struct {
	mu      sync.RWMutex
	priv    ed25519.PrivateKey
	pub     ed25519.PublicKey
	channel string
	keyPath string
	closed  bool
}

type PeerJWTHeader struct {
	Alg string `json:"alg"`
	Typ string `json:"typ"`
}

type PeerJWTClaims struct {
	Iss  string `json:"iss"`
	Aud  string `json:"aud"`
	Iat  int64  `json:"iat"`
	Exp  int64  `json:"exp"`
	Jti  string `json:"jti"`
	B256 string `json:"b256"`
}

type replayEntry struct {
	jti string
	exp int64
}

type BoundedReplayCache struct {
	mu      sync.Mutex
	limit   int
	entries map[string]int64
	order   []replayEntry
}

func NewBoundedReplayCache(limit int) *BoundedReplayCache {
	if limit <= 0 {
		limit = defaultReplayLimit
	}
	return &BoundedReplayCache{
		limit:   limit,
		entries: make(map[string]int64, limit),
		order:   make([]replayEntry, 0, limit),
	}
}

func (c *BoundedReplayCache) CheckAndRecord(jti string, exp int64, nowUnix int64) error {
	if strings.TrimSpace(jti) == "" {
		return ErrInvalidJWTClaims
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.evictExpiredLocked(nowUnix)
	if _, exists := c.entries[jti]; exists {
		return ErrReplayDetected
	}
	for len(c.entries) >= c.limit && len(c.order) > 0 {
		oldest := c.order[0]
		c.order = c.order[1:]
		if curExp, ok := c.entries[oldest.jti]; ok && curExp == oldest.exp {
			delete(c.entries, oldest.jti)
		}
	}
	c.entries[jti] = exp
	c.order = append(c.order, replayEntry{jti: jti, exp: exp})
	return nil
}

func (c *BoundedReplayCache) Len() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.entries)
}

func (c *BoundedReplayCache) evictExpiredLocked(nowUnix int64) {
	if len(c.order) == 0 {
		return
	}
	kept := c.order[:0]
	for _, item := range c.order {
		if item.exp <= nowUnix {
			if curExp, ok := c.entries[item.jti]; ok && curExp == item.exp {
				delete(c.entries, item.jti)
			}
			continue
		}
		kept = append(kept, item)
	}
	c.order = kept
}

func LoadOrGenerateIdentity(profileDir, channel string) (*DeviceIdentity, error) {
	if strings.TrimSpace(profileDir) == "" {
		return nil, errors.New("identity: empty profileDir")
	}
	if err := ensureSecureDir(profileDir); err != nil {
		return nil, err
	}
	keyPath := filepath.Join(profileDir, identityFileName)
	info, err := os.Lstat(keyPath)
	if err == nil {
		if info.Mode()&os.ModeSymlink != 0 {
			return nil, ErrSymlinkRejected
		}
		if !info.Mode().IsRegular() {
			return nil, ErrInsecurePermissions
		}
		if info.Mode().Perm()&0o077 != 0 {
			return nil, ErrInsecurePermissions
		}
		raw, readErr := os.ReadFile(keyPath)
		if readErr != nil {
			return nil, readErr
		}
		defer clear(raw)
		seed, parseErr := decodeSeedBytes(raw)
		if parseErr != nil {
			return nil, parseErr
		}
		defer clear(seed)
		id, buildErr := IdentityFromSeed(seed, channel)
		if buildErr != nil {
			return nil, buildErr
		}
		id.keyPath = keyPath
		return id, nil
	}
	if !os.IsNotExist(err) {
		return nil, err
	}
	seed := make([]byte, ed25519.SeedSize)
	if _, randErr := rand.Read(seed); randErr != nil {
		return nil, randErr
	}
	defer clear(seed)
	f, openErr := os.OpenFile(keyPath, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if openErr != nil {
		return nil, openErr
	}
	if _, writeErr := f.Write(seed); writeErr != nil {
		_ = f.Close()
		_ = os.Remove(keyPath)
		return nil, writeErr
	}
	if chmodErr := f.Chmod(0o600); chmodErr != nil {
		_ = f.Close()
		_ = os.Remove(keyPath)
		return nil, chmodErr
	}
	if closeErr := f.Close(); closeErr != nil {
		_ = os.Remove(keyPath)
		return nil, closeErr
	}
	id, buildErr := IdentityFromSeed(seed, channel)
	if buildErr != nil {
		return nil, buildErr
	}
	id.keyPath = keyPath
	return id, nil
}

func ensureSecureDir(dir string) error {
	info, err := os.Lstat(dir)
	if err == nil {
		if info.Mode()&os.ModeSymlink != 0 {
			return ErrSymlinkRejected
		}
		if !info.IsDir() {
			return ErrInsecurePermissions
		}
		if info.Mode().Perm()&0o077 != 0 {
			return ErrInsecurePermissions
		}
		return nil
	}
	if !os.IsNotExist(err) {
		return err
	}
	if mkErr := os.MkdirAll(dir, 0o700); mkErr != nil {
		return mkErr
	}
	return os.Chmod(dir, 0o700)
}

func decodeSeedBytes(raw []byte) ([]byte, error) {
	if len(raw) == ed25519.SeedSize {
		out := make([]byte, ed25519.SeedSize)
		copy(out, raw)
		return out, nil
	}
	trimmed := strings.TrimSpace(string(raw))
	decoded, err := base64.RawURLEncoding.DecodeString(trimmed)
	if err == nil && len(decoded) == ed25519.SeedSize {
		return decoded, nil
	}
	return nil, ErrInvalidSeedLength
}

func NewEphemeralIdentity(channel string) (*DeviceIdentity, error) {
	seed := make([]byte, ed25519.SeedSize)
	if _, err := rand.Read(seed); err != nil {
		return nil, err
	}
	defer clear(seed)
	return IdentityFromSeed(seed, channel)
}

func IdentityFromSeed(seed []byte, channel string) (*DeviceIdentity, error) {
	if len(seed) != ed25519.SeedSize {
		return nil, ErrInvalidSeedLength
	}
	priv := ed25519.NewKeyFromSeed(seed)
	pub := make(ed25519.PublicKey, ed25519.PublicKeySize)
	copy(pub, priv[ed25519.SeedSize:])
	return &DeviceIdentity{
		priv:    priv,
		pub:     pub,
		channel: channel,
	}, nil
}

func (d *DeviceIdentity) Close() {
	d.mu.Lock()
	defer d.mu.Unlock()
	clear(d.priv)
	d.closed = true
}

func (d *DeviceIdentity) Channel() string {
	return d.channel
}

func (d *DeviceIdentity) KeyPath() string {
	return d.keyPath
}

func (d *DeviceIdentity) PublicKeyB64URL() string {
	d.mu.RLock()
	defer d.mu.RUnlock()
	return base64.RawURLEncoding.EncodeToString(d.pub)
}

func (d *DeviceIdentity) SignB64URL(msg []byte) (string, error) {
	d.mu.RLock()
	defer d.mu.RUnlock()
	if d.closed {
		return "", ErrIdentityClosed
	}
	sig := ed25519.Sign(d.priv, msg)
	return base64.RawURLEncoding.EncodeToString(sig), nil
}

func VerifyB64URL(pubKeyB64URL string, msg []byte, sigB64URL string) error {
	pubBytes, err := base64.RawURLEncoding.DecodeString(pubKeyB64URL)
	if err != nil || len(pubBytes) != ed25519.PublicKeySize {
		return ErrInvalidSignature
	}
	sigBytes, err := base64.RawURLEncoding.DecodeString(sigB64URL)
	if err != nil || len(sigBytes) != ed25519.SignatureSize {
		return ErrInvalidSignature
	}
	if !ed25519.Verify(ed25519.PublicKey(pubBytes), msg, sigBytes) {
		return ErrInvalidSignature
	}
	return nil
}

func (d *DeviceIdentity) SignPeerJWT(callerHarnessID, audience string, rawBody []byte, ttlSecs int64) (string, error) {
	if strings.TrimSpace(callerHarnessID) == "" || strings.TrimSpace(audience) == "" || ttlSecs <= 0 {
		return "", ErrInvalidJWTClaims
	}
	jtiBytes := make([]byte, 16)
	if _, err := rand.Read(jtiBytes); err != nil {
		return "", err
	}
	now := time.Now().Unix()
	sum := sha256.Sum256(rawBody)
	headerJSON, err := json.Marshal(PeerJWTHeader{Alg: "EdDSA", Typ: "JWT"})
	if err != nil {
		return "", err
	}
	claimsJSON, err := json.Marshal(PeerJWTClaims{
		Iss:  callerHarnessID,
		Aud:  audience,
		Iat:  now,
		Exp:  now + ttlSecs,
		Jti:  hex.EncodeToString(jtiBytes),
		B256: hex.EncodeToString(sum[:]),
	})
	if err != nil {
		return "", err
	}
	signingInput := base64.RawURLEncoding.EncodeToString(headerJSON) + "." + base64.RawURLEncoding.EncodeToString(claimsJSON)
	sigB64, err := d.SignB64URL([]byte(signingInput))
	if err != nil {
		return "", err
	}
	return signingInput + "." + sigB64, nil
}

func VerifyPeerJWT(token, pubKeyB64URL, expectedAudience string, rawBody []byte, now time.Time, replay *BoundedReplayCache) (*PeerJWTClaims, error) {
	parts := strings.Split(token, ".")
	if len(parts) != 3 {
		return nil, ErrInvalidJWTFormat
	}
	headerBytes, err := base64.RawURLEncoding.DecodeString(parts[0])
	if err != nil {
		return nil, ErrInvalidJWTHeader
	}
	var hdr PeerJWTHeader
	if err := json.Unmarshal(headerBytes, &hdr); err != nil {
		return nil, ErrInvalidJWTHeader
	}
	if hdr.Alg != "EdDSA" || (hdr.Typ != "" && hdr.Typ != "JWT") {
		return nil, ErrInvalidJWTHeader
	}
	signingInput := parts[0] + "." + parts[1]
	if err := VerifyB64URL(pubKeyB64URL, []byte(signingInput), parts[2]); err != nil {
		return nil, fmt.Errorf("%w: %v", ErrInvalidSignature, err)
	}
	payloadBytes, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return nil, ErrInvalidJWTClaims
	}
	var claims PeerJWTClaims
	if err := json.Unmarshal(payloadBytes, &claims); err != nil {
		return nil, ErrInvalidJWTClaims
	}
	if strings.TrimSpace(claims.Iss) == "" || strings.TrimSpace(claims.Jti) == "" {
		return nil, ErrInvalidJWTClaims
	}
	if expectedAudience != "" && claims.Aud != expectedAudience {
		return nil, ErrJWTAudienceMismatch
	}
	nowUnix := now.Unix()
	if claims.Exp <= nowUnix || claims.Iat > nowUnix+defaultClockSkew {
		return nil, ErrJWTExpired
	}
	expectedSum := sha256.Sum256(rawBody)
	expectedHex := hex.EncodeToString(expectedSum[:])
	if subtle.ConstantTimeCompare([]byte(claims.B256), []byte(expectedHex)) != 1 {
		return nil, ErrJWTBodyDigestMismatch
	}
	if replay != nil {
		if err := replay.CheckAndRecord(claims.Jti, claims.Exp, nowUnix); err != nil {
			return nil, err
		}
	}
	return &claims, nil
}
