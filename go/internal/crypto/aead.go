package crypto

import (
	"crypto/ecdh"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"math/bits"
)

const (
	ChaCha20KeySize   = 32
	ChaCha20NonceSize = 12
	Poly1305TagSize   = 16
)

var (
	ErrInvalidKeyLength   = errors.New("aead: key must be 32 bytes")
	ErrInvalidNonceLength = errors.New("aead: nonce must be 12 bytes")
	ErrCiphertextTooShort = errors.New("aead: ciphertext shorter than authentication tag")
	ErrAuthFailed         = errors.New("aead: message authentication failed")
)

type X25519KeyPair struct {
	Private *ecdh.PrivateKey
	Public  *ecdh.PublicKey
}

func (kp *X25519KeyPair) PublicB64URL() string {
	return base64.RawURLEncoding.EncodeToString(kp.Public.Bytes())
}

func GenerateX25519KeyPair() (*X25519KeyPair, error) {
	priv, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return nil, err
	}
	return &X25519KeyPair{
		Private: priv,
		Public:  priv.PublicKey(),
	}, nil
}

func DeriveSessionKey(priv *ecdh.PrivateKey, peerPubBytes []byte, salt, info []byte) ([]byte, error) {
	peerPub, err := ecdh.X25519().NewPublicKey(peerPubBytes)
	if err != nil {
		return nil, err
	}
	shared, err := priv.ECDH(peerPub)
	if err != nil {
		return nil, err
	}
	defer clear(shared)
	return hkdf.Key(sha256.New, shared, salt, string(info), ChaCha20KeySize)
}

func SealChaCha20Poly1305(key, nonce, plaintext, aad []byte) ([]byte, error) {
	if len(key) != ChaCha20KeySize {
		return nil, ErrInvalidKeyLength
	}
	if len(nonce) != ChaCha20NonceSize {
		return nil, ErrInvalidNonceLength
	}
	var otkBlock [64]byte
	chacha20Block(key, 0, nonce, &otkBlock)
	defer clear(otkBlock[:])

	out := make([]byte, len(plaintext)+Poly1305TagSize)
	chacha20XOR(key, 1, nonce, out[:len(plaintext)], plaintext)
	tag := poly1305AEADTag(otkBlock[:32], aad, out[:len(plaintext)])
	copy(out[len(plaintext):], tag[:])
	return out, nil
}

func OpenChaCha20Poly1305(key, nonce, ciphertextWithTag, aad []byte) ([]byte, error) {
	if len(key) != ChaCha20KeySize {
		return nil, ErrInvalidKeyLength
	}
	if len(nonce) != ChaCha20NonceSize {
		return nil, ErrInvalidNonceLength
	}
	if len(ciphertextWithTag) < Poly1305TagSize {
		return nil, ErrCiphertextTooShort
	}
	ctLen := len(ciphertextWithTag) - Poly1305TagSize
	ct := ciphertextWithTag[:ctLen]
	tag := ciphertextWithTag[ctLen:]

	var otkBlock [64]byte
	chacha20Block(key, 0, nonce, &otkBlock)
	defer clear(otkBlock[:])

	expectedTag := poly1305AEADTag(otkBlock[:32], aad, ct)
	if subtle.ConstantTimeCompare(tag, expectedTag[:]) != 1 {
		return nil, ErrAuthFailed
	}
	plaintext := make([]byte, ctLen)
	chacha20XOR(key, 1, nonce, plaintext, ct)
	return plaintext, nil
}

func chacha20QuarterRound(s *[16]uint32, a, b, c, d int) {
	s[a] += s[b]
	s[d] = bits.RotateLeft32(s[d]^s[a], 16)
	s[c] += s[d]
	s[b] = bits.RotateLeft32(s[b]^s[c], 12)
	s[a] += s[b]
	s[d] = bits.RotateLeft32(s[d]^s[a], 8)
	s[c] += s[d]
	s[b] = bits.RotateLeft32(s[b]^s[c], 7)
}

func chacha20Block(key []byte, counter uint32, nonce []byte, out *[64]byte) {
	var init [16]uint32
	init[0] = 0x61707865
	init[1] = 0x3320646e
	init[2] = 0x79622d32
	init[3] = 0x6b206574
	for i := 0; i < 8; i++ {
		init[4+i] = binary.LittleEndian.Uint32(key[4*i:])
	}
	init[12] = counter
	init[13] = binary.LittleEndian.Uint32(nonce[0:4])
	init[14] = binary.LittleEndian.Uint32(nonce[4:8])
	init[15] = binary.LittleEndian.Uint32(nonce[8:12])

	work := init
	for i := 0; i < 10; i++ {
		chacha20QuarterRound(&work, 0, 4, 8, 12)
		chacha20QuarterRound(&work, 1, 5, 9, 13)
		chacha20QuarterRound(&work, 2, 6, 10, 14)
		chacha20QuarterRound(&work, 3, 7, 11, 15)
		chacha20QuarterRound(&work, 0, 5, 10, 15)
		chacha20QuarterRound(&work, 1, 6, 11, 12)
		chacha20QuarterRound(&work, 2, 7, 8, 13)
		chacha20QuarterRound(&work, 3, 4, 9, 14)
	}
	for i := 0; i < 16; i++ {
		binary.LittleEndian.PutUint32(out[4*i:], work[i]+init[i])
	}
}

func chacha20XOR(key []byte, counter uint32, nonce []byte, dst, src []byte) {
	var block [64]byte
	defer clear(block[:])
	offset := 0
	for offset < len(src) {
		chacha20Block(key, counter, nonce, &block)
		counter++
		n := len(src) - offset
		if n > 64 {
			n = 64
		}
		for i := 0; i < n; i++ {
			dst[offset+i] = src[offset+i] ^ block[i]
		}
		offset += n
	}
}

type poly1305State struct {
	r   [5]uint32
	h   [5]uint32
	pad [4]uint32
}

func newPoly1305(key []byte) *poly1305State {
	t0 := binary.LittleEndian.Uint32(key[0:4])
	t1 := binary.LittleEndian.Uint32(key[4:8])
	t2 := binary.LittleEndian.Uint32(key[8:12])
	t3 := binary.LittleEndian.Uint32(key[12:16])

	var st poly1305State
	st.r[0] = t0 & 0x03ffffff
	st.r[1] = ((t0 >> 26) | (t1 << 6)) & 0x03ffff03
	st.r[2] = ((t1 >> 20) | (t2 << 12)) & 0x03ffc0ff
	st.r[3] = ((t2 >> 14) | (t3 << 18)) & 0x03f03fff
	st.r[4] = (t3 >> 8) & 0x000fffff

	st.pad[0] = binary.LittleEndian.Uint32(key[16:20])
	st.pad[1] = binary.LittleEndian.Uint32(key[20:24])
	st.pad[2] = binary.LittleEndian.Uint32(key[24:28])
	st.pad[3] = binary.LittleEndian.Uint32(key[28:32])
	return &st
}

func (st *poly1305State) block(msg []byte, final bool) {
	var buf [16]byte
	copy(buf[:], msg)
	hibits := uint32(1 << 24)
	if final && len(msg) < 16 {
		buf[len(msg)] = 1
		hibits = 0
	}
	t0 := binary.LittleEndian.Uint32(buf[0:4])
	t1 := binary.LittleEndian.Uint32(buf[4:8])
	t2 := binary.LittleEndian.Uint32(buf[8:12])
	t3 := binary.LittleEndian.Uint32(buf[12:16])

	h0 := st.h[0] + (t0 & 0x03ffffff)
	h1 := st.h[1] + (((t0 >> 26) | (t1 << 6)) & 0x03ffffff)
	h2 := st.h[2] + (((t1 >> 20) | (t2 << 12)) & 0x03ffffff)
	h3 := st.h[3] + (((t2 >> 14) | (t3 << 18)) & 0x03ffffff)
	h4 := st.h[4] + (t3 >> 8) + hibits

	r0, r1, r2, r3, r4 := uint64(st.r[0]), uint64(st.r[1]), uint64(st.r[2]), uint64(st.r[3]), uint64(st.r[4])
	s1, s2, s3, s4 := r1*5, r2*5, r3*5, r4*5

	d0 := uint64(h0)*r0 + uint64(h1)*s4 + uint64(h2)*s3 + uint64(h3)*s2 + uint64(h4)*s1
	d1 := uint64(h0)*r1 + uint64(h1)*r0 + uint64(h2)*s4 + uint64(h3)*s3 + uint64(h4)*s2
	d2 := uint64(h0)*r2 + uint64(h1)*r1 + uint64(h2)*r0 + uint64(h3)*s4 + uint64(h4)*s3
	d3 := uint64(h0)*r3 + uint64(h1)*r2 + uint64(h2)*r1 + uint64(h3)*r0 + uint64(h4)*s4
	d4 := uint64(h0)*r4 + uint64(h1)*r3 + uint64(h2)*r2 + uint64(h3)*r1 + uint64(h4)*r0

	c := uint32(d0 >> 26)
	h0 = uint32(d0) & 0x03ffffff
	d1 += uint64(c)
	c = uint32(d1 >> 26)
	h1 = uint32(d1) & 0x03ffffff
	d2 += uint64(c)
	c = uint32(d2 >> 26)
	h2 = uint32(d2) & 0x03ffffff
	d3 += uint64(c)
	c = uint32(d3 >> 26)
	h3 = uint32(d3) & 0x03ffffff
	d4 += uint64(c)
	c = uint32(d4 >> 26)
	h4 = uint32(d4) & 0x03ffffff
	h0 += c * 5
	c = h0 >> 26
	h0 &= 0x03ffffff
	h1 += c

	st.h = [5]uint32{h0, h1, h2, h3, h4}
}

func (st *poly1305State) writePadded(data []byte) {
	for len(data) >= 16 {
		st.block(data[:16], false)
		data = data[16:]
	}
	if len(data) > 0 {
		var padded [16]byte
		copy(padded[:], data)
		st.block(padded[:], false)
	}
}

func (st *poly1305State) finish() [Poly1305TagSize]byte {
	h0, h1, h2, h3, h4 := st.h[0], st.h[1], st.h[2], st.h[3], st.h[4]
	c := h1 >> 26
	h1 &= 0x03ffffff
	h2 += c
	c = h2 >> 26
	h2 &= 0x03ffffff
	h3 += c
	c = h3 >> 26
	h3 &= 0x03ffffff
	h4 += c
	c = h4 >> 26
	h4 &= 0x03ffffff
	h0 += c * 5
	c = h0 >> 26
	h0 &= 0x03ffffff
	h1 += c

	g0 := h0 + 5
	c = g0 >> 26
	g0 &= 0x03ffffff
	g1 := h1 + c
	c = g1 >> 26
	g1 &= 0x03ffffff
	g2 := h2 + c
	c = g2 >> 26
	g2 &= 0x03ffffff
	g3 := h3 + c
	c = g3 >> 26
	g3 &= 0x03ffffff
	g4 := h4 + c - (1 << 26)

	mask := (g4 >> 31) - 1
	g0 &= mask
	g1 &= mask
	g2 &= mask
	g3 &= mask
	g4 &= mask
	mask = ^mask
	h0 = (h0 & mask) | g0
	h1 = (h1 & mask) | g1
	h2 = (h2 & mask) | g2
	h3 = (h3 & mask) | g3
	h4 = (h4 & mask) | g4

	f0 := uint64((h0)|(h1<<26)) + uint64(st.pad[0])
	f1 := uint64((h1>>6)|(h2<<20)) + uint64(st.pad[1]) + (f0 >> 32)
	f2 := uint64((h2>>12)|(h3<<14)) + uint64(st.pad[2]) + (f1 >> 32)
	f3 := uint64((h3>>18)|(h4<<8)) + uint64(st.pad[3]) + (f2 >> 32)

	var tag [Poly1305TagSize]byte
	binary.LittleEndian.PutUint32(tag[0:4], uint32(f0))
	binary.LittleEndian.PutUint32(tag[4:8], uint32(f1))
	binary.LittleEndian.PutUint32(tag[8:12], uint32(f2))
	binary.LittleEndian.PutUint32(tag[12:16], uint32(f3))
	return tag
}

func poly1305AEADTag(otk, aad, ct []byte) [Poly1305TagSize]byte {
	st := newPoly1305(otk)
	st.writePadded(aad)
	st.writePadded(ct)
	var lens [16]byte
	binary.LittleEndian.PutUint64(lens[0:8], uint64(len(aad)))
	binary.LittleEndian.PutUint64(lens[8:16], uint64(len(ct)))
	st.block(lens[:], false)
	return st.finish()
}
