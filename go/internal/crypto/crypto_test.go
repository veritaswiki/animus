package crypto

import (
	"bytes"
	"encoding/hex"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestJCSCanonicalization(t *testing.T) {
	cases := []struct {
		name string
		raw  string
		want string
	}{
		{
			name: "nested-key-sort",
			raw:  `{"z":1,"m":"hello","a":{"d":true,"c":null,"b":[3,2,1]}}`,
			want: `{"a":{"b":[3,2,1],"c":null,"d":true},"m":"hello","z":1}`,
		},
		{
			name: "negative-zero",
			raw:  `{"n":-0.0}`,
			want: `{"n":0}`,
		},
		{
			name: "utf16-key-order",
			raw:  "{\"\uE000\":1,\"😀\":2}",
			want: "{\"😀\":2,\"\uE000\":1}",
		},
		{
			name: "es6-number-formatting",
			raw:  `{"a":1e20,"b":1e21,"c":0.000001,"d":0.0000001,"e":1.0}`,
			want: `{"a":100000000000000000000,"b":1e+21,"c":0.000001,"d":1e-7,"e":1}`,
		},
		{
			name: "control-char-escaping",
			raw:  "{\"s\":\"a\\nb\\tc\\u0001\\u001f\\\"\\\\\"}",
			want: `{"s":"a\nb\tc\u0001\u001f\"\\"}`,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got, err := CanonicalizeJSON([]byte(tc.raw))
			if err != nil {
				t.Fatalf("CanonicalizeJSON error: %v", err)
			}
			if got != tc.want {
				t.Fatalf("got %s, want %s", got, tc.want)
			}
		})
	}
}

func TestIdentityLoadReloadAndSymlinkRejection(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "profile")
	id1, err := LoadOrGenerateIdentity(dir, "dev")
	if err != nil {
		t.Fatalf("LoadOrGenerateIdentity create failed: %v", err)
	}
	pub1 := id1.PublicKeyB64URL()
	info, err := os.Stat(dir)
	if err != nil {
		t.Fatalf("stat profileDir failed: %v", err)
	}
	if info.Mode().Perm() != 0o700 {
		t.Fatalf("expected 0700 dir perm, got %o", info.Mode().Perm())
	}
	kInfo, err := os.Stat(id1.KeyPath())
	if err != nil {
		t.Fatalf("stat keyPath failed: %v", err)
	}
	if kInfo.Mode().Perm() != 0o600 {
		t.Fatalf("expected 0600 key perm, got %o", kInfo.Mode().Perm())
	}

	id2, err := LoadOrGenerateIdentity(dir, "dev")
	if err != nil {
		t.Fatalf("LoadOrGenerateIdentity reload failed: %v", err)
	}
	if id2.PublicKeyB64URL() != pub1 {
		t.Fatalf("reloaded key mismatch: %s vs %s", id2.PublicKeyB64URL(), pub1)
	}

	id1.Close()
	if _, err := id1.SignB64URL([]byte("test")); !errors.Is(err, ErrIdentityClosed) {
		t.Fatalf("expected ErrIdentityClosed after Close, got %v", err)
	}

	if err := os.Chmod(id2.KeyPath(), 0o644); err != nil {
		t.Fatalf("chmod failed: %v", err)
	}
	if _, err := LoadOrGenerateIdentity(dir, "dev"); !errors.Is(err, ErrInsecurePermissions) {
		t.Fatalf("expected ErrInsecurePermissions for 0644 key, got %v", err)
	}

	symDir := filepath.Join(t.TempDir(), "sym-profile")
	if err := os.MkdirAll(symDir, 0o700); err != nil {
		t.Fatalf("mkdir failed: %v", err)
	}
	target := filepath.Join(t.TempDir(), "real.key")
	if err := os.WriteFile(target, bytes.Repeat([]byte{7}, 32), 0o600); err != nil {
		t.Fatalf("write target failed: %v", err)
	}
	if err := os.Symlink(target, filepath.Join(symDir, identityFileName)); err != nil {
		t.Fatalf("symlink failed: %v", err)
	}
	if _, err := LoadOrGenerateIdentity(symDir, "dev"); !errors.Is(err, ErrSymlinkRejected) {
		t.Fatalf("expected ErrSymlinkRejected, got %v", err)
	}
}

func TestPeerJWTSignVerifyReplayAndBodyTamper(t *testing.T) {
	id, err := NewEphemeralIdentity("dev")
	if err != nil {
		t.Fatalf("NewEphemeralIdentity failed: %v", err)
	}
	defer id.Close()

	body := []byte(`{"task":"audit"}`)
	token, err := id.SignPeerJWT("harness-a", "harness-b", body, 60)
	if err != nil {
		t.Fatalf("SignPeerJWT failed: %v", err)
	}
	cache := NewBoundedReplayCache(16)
	claims, err := VerifyPeerJWT(token, id.PublicKeyB64URL(), "harness-b", body, time.Now(), cache)
	if err != nil {
		t.Fatalf("VerifyPeerJWT failed: %v", err)
	}
	if claims.Iss != "harness-a" || claims.Aud != "harness-b" {
		t.Fatalf("unexpected claims: %+v", claims)
	}
	if _, err := VerifyPeerJWT(token, id.PublicKeyB64URL(), "harness-b", body, time.Now(), cache); !errors.Is(err, ErrReplayDetected) {
		t.Fatalf("expected ErrReplayDetected, got %v", err)
	}
	if _, err := VerifyPeerJWT(token, id.PublicKeyB64URL(), "harness-b", []byte(`{"task":"tampered"}`), time.Now(), nil); !errors.Is(err, ErrJWTBodyDigestMismatch) {
		t.Fatalf("expected ErrJWTBodyDigestMismatch, got %v", err)
	}
	if _, err := VerifyPeerJWT(token, id.PublicKeyB64URL(), "wrong-aud", body, time.Now(), nil); !errors.Is(err, ErrJWTAudienceMismatch) {
		t.Fatalf("expected ErrJWTAudienceMismatch, got %v", err)
	}
	if _, err := VerifyPeerJWT(token, id.PublicKeyB64URL(), "harness-b", body, time.Now().Add(120*time.Second), nil); !errors.Is(err, ErrJWTExpired) {
		t.Fatalf("expected ErrJWTExpired, got %v", err)
	}
}

func TestRFC8439ChaCha20Poly1305AndX25519(t *testing.T) {
	key, _ := hex.DecodeString("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
	nonce, _ := hex.DecodeString("070000004041424344454647")
	aad, _ := hex.DecodeString("50515253c0c1c2c3c4c5c6c7")
	plaintext := []byte("Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.")
	wantCT, _ := hex.DecodeString(
		"d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d6" +
			"3dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b36" +
			"92ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc" +
			"3ff4def08e4b7a9de576d26586cec64b6116",
	)
	wantTag, _ := hex.DecodeString("1ae10b594f09e26a7e902ecbd0600691")

	sealed, err := SealChaCha20Poly1305(key, nonce, plaintext, aad)
	if err != nil {
		t.Fatalf("SealChaCha20Poly1305 failed: %v", err)
	}
	wantFull := append(append([]byte{}, wantCT...), wantTag...)
	if !bytes.Equal(sealed, wantFull) {
		t.Fatalf("RFC 8439 vector mismatch:\ngot:  %x\nwant: %x", sealed, wantFull)
	}
	opened, err := OpenChaCha20Poly1305(key, nonce, sealed, aad)
	if err != nil {
		t.Fatalf("OpenChaCha20Poly1305 failed: %v", err)
	}
	if !bytes.Equal(opened, plaintext) {
		t.Fatalf("decrypted plaintext mismatch")
	}

	tampered := append([]byte{}, sealed...)
	tampered[len(tampered)-1] ^= 0x01
	if _, err := OpenChaCha20Poly1305(key, nonce, tampered, aad); !errors.Is(err, ErrAuthFailed) {
		t.Fatalf("expected ErrAuthFailed on tampered tag, got %v", err)
	}

	alice, err := GenerateX25519KeyPair()
	if err != nil {
		t.Fatalf("alice keygen failed: %v", err)
	}
	bob, err := GenerateX25519KeyPair()
	if err != nil {
		t.Fatalf("bob keygen failed: %v", err)
	}
	salt := []byte("animus-test-salt")
	info := []byte("noema-cipher/v1")
	kAlice, err := DeriveSessionKey(alice.Private, bob.Public.Bytes(), salt, info)
	if err != nil {
		t.Fatalf("DeriveSessionKey alice failed: %v", err)
	}
	kBob, err := DeriveSessionKey(bob.Private, alice.Public.Bytes(), salt, info)
	if err != nil {
		t.Fatalf("DeriveSessionKey bob failed: %v", err)
	}
	if !bytes.Equal(kAlice, kBob) {
		t.Fatalf("X25519 derived session keys mismatch")
	}
}

func TestRedactSensitive(t *testing.T) {
	sample := strings.Join([]string{
		"api=" + "sk-" + "proj-" + strings.Repeat("a", 24),
		"gh=" + "ghp_" + strings.Repeat("B", 36),
		"pem=" + "-----BEGIN " + "PRIVATE KEY-----",
		"auth=" + "Bearer " + strings.Repeat("z", 32),
		"ip=" + "100." + "100.31.120",
		"cidr=" + "100." + "64.0.0/10",
		"unix=" + "/" + "home" + "/alice/secret.txt",
		"win=" + "C:\\" + "Users" + "\\alice\\secret.txt",
		"mail=" + "dev@" + "local",
	}, " ")

	detected := DetectSensitivePatterns(sample)
	expectedRules := []string{
		"bearer-token",
		"github-token",
		"hardcoded-unix-home-path",
		"hardcoded-win-home-path",
		"local-placeholder-email",
		"openai-or-anthropic-key",
		"private-key-header",
		"tailscale-cgnat-ip",
	}
	if len(detected) != len(expectedRules) {
		t.Fatalf("detected rules mismatch: got %v, want %v", detected, expectedRules)
	}
	for i := range expectedRules {
		if detected[i] != expectedRules[i] {
			t.Fatalf("rule[%d]: got %s, want %s", i, detected[i], expectedRules[i])
		}
	}

	redacted, rules := RedactSensitive(sample)
	if len(rules) != len(expectedRules) {
		t.Fatalf("redacted rules mismatch: got %v", rules)
	}
	if !strings.Contains(redacted, "100."+"64.0.0/10") {
		t.Fatalf("CIDR label should be preserved, got: %s", redacted)
	}
	if remaining := DetectSensitivePatterns(redacted); len(remaining) != 0 {
		t.Fatalf("redacted output still contains sensitive patterns: %v", remaining)
	}
}
