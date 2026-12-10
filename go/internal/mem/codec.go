package mem

import (
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/veritaswiki/animus/go/internal/crypto"
)

func ensureSecureDir(path string) error {
	if strings.TrimSpace(path) == "" {
		return ErrInvalidInput
	}
	info, err := os.Lstat(path)
	if err != nil {
		if !os.IsNotExist(err) {
			return err
		}
		if mkErr := os.MkdirAll(path, 0o700); mkErr != nil {
			return mkErr
		}
		if chErr := os.Chmod(path, 0o700); chErr != nil {
			return chErr
		}
		info, err = os.Lstat(path)
		if err != nil {
			return err
		}
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return ErrSymlinkRejected
	}
	if !info.IsDir() {
		return ErrNotDirectory
	}
	if info.Mode().Perm()&0o077 != 0 {
		return ErrInsecurePermissions
	}
	return nil
}

func readFileBounded(path string, maxBytes int64) ([]byte, error) {
	if strings.TrimSpace(path) == "" || maxBytes <= 0 {
		return nil, ErrInvalidInput
	}
	lstatInfo, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if lstatInfo.Mode()&os.ModeSymlink != 0 {
		return nil, ErrSymlinkRejected
	}
	if !lstatInfo.Mode().IsRegular() {
		return nil, ErrNotRegularFile
	}
	if lstatInfo.Mode().Perm()&0o077 != 0 {
		return nil, ErrInsecurePermissions
	}
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer func() { _ = f.Close() }()
	fdInfo, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if !os.SameFile(lstatInfo, fdInfo) {
		return nil, ErrTOCTOUDetected
	}
	if !fdInfo.Mode().IsRegular() {
		return nil, ErrNotRegularFile
	}
	if fdInfo.Mode().Perm()&0o077 != 0 {
		return nil, ErrInsecurePermissions
	}
	if fdInfo.Size() > maxBytes {
		return nil, ErrFileTooLarge
	}
	buf, err := io.ReadAll(io.LimitReader(f, maxBytes+1))
	if err != nil {
		return nil, err
	}
	if int64(len(buf)) > maxBytes {
		return nil, ErrFileTooLarge
	}
	return buf, nil
}

func syncDir(dir string) error {
	d, err := os.Open(dir)
	if err != nil {
		return err
	}
	syncErr := d.Sync()
	closeErr := d.Close()
	if syncErr != nil {
		return syncErr
	}
	return closeErr
}

func writeFileAtomic(dir, targetPath string, data []byte) error {
	if err := ensureSecureDir(dir); err != nil {
		return err
	}
	if existing, err := os.Lstat(targetPath); err == nil {
		if existing.Mode()&os.ModeSymlink != 0 {
			return ErrSymlinkRejected
		}
		if !existing.Mode().IsRegular() {
			return ErrNotRegularFile
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".mem-tmp-*")
	if err != nil {
		return err
	}
	tmpPath := tmp.Name()
	cleanup := func(e error) error {
		_ = tmp.Close()
		_ = os.Remove(tmpPath)
		return e
	}
	if err := tmp.Chmod(0o600); err != nil {
		return cleanup(err)
	}
	n, err := tmp.Write(data)
	if err != nil {
		return cleanup(err)
	}
	if n != len(data) {
		return cleanup(io.ErrShortWrite)
	}
	if err := tmp.Sync(); err != nil {
		return cleanup(err)
	}
	if err := tmp.Close(); err != nil {
		_ = os.Remove(tmpPath)
		return err
	}
	if err := os.Rename(tmpPath, targetPath); err != nil {
		_ = os.Remove(tmpPath)
		return err
	}
	return syncDir(dir)
}

func parseBlobRef(blobRef string) (string, error) {
	if !strings.HasPrefix(blobRef, BlobRefPrefix) {
		return "", ErrInvalidBlobRef
	}
	hexHash := strings.TrimPrefix(blobRef, BlobRefPrefix)
	if len(hexHash) != 64 {
		return "", ErrInvalidBlobRef
	}
	for i := 0; i < len(hexHash); i++ {
		c := hexHash[i]
		isDigit := c >= '0' && c <= '9'
		isLowerHex := c >= 'a' && c <= 'f'
		if !isDigit && !isLowerHex {
			return "", ErrInvalidBlobRef
		}
	}
	return hexHash, nil
}

func writeBlob(blobsDir string, raw []byte) (string, error) {
	if err := ensureSecureDir(blobsDir); err != nil {
		return "", err
	}
	sum := sha256.Sum256(raw)
	hexHash := hex.EncodeToString(sum[:])
	ref := BlobRefPrefix + hexHash
	blobPath := filepath.Join(blobsDir, hexHash+".gz")
	if info, err := os.Lstat(blobPath); err == nil {
		if info.Mode()&os.ModeSymlink != 0 {
			return "", ErrSymlinkRejected
		}
		if !info.Mode().IsRegular() {
			return "", ErrNotRegularFile
		}
		if info.Mode().Perm()&0o077 != 0 {
			return "", ErrInsecurePermissions
		}
		return ref, nil
	} else if !os.IsNotExist(err) {
		return "", err
	}
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	if _, err := gz.Write(raw); err != nil {
		_ = gz.Close()
		return "", err
	}
	if err := gz.Close(); err != nil {
		return "", err
	}
	if err := writeFileAtomic(blobsDir, blobPath, buf.Bytes()); err != nil {
		return "", err
	}
	return ref, nil
}

func readBlob(blobsDir, blobRef string, maxCompressed, maxUncompressed int64) (string, error) {
	hexHash, err := parseBlobRef(blobRef)
	if err != nil {
		return "", err
	}
	if maxCompressed <= 0 || maxUncompressed <= 0 {
		return "", ErrInvalidInput
	}
	blobPath := filepath.Join(blobsDir, hexHash+".gz")
	compressed, err := readFileBounded(blobPath, maxCompressed)
	if err != nil {
		return "", err
	}
	gz, err := gzip.NewReader(bytes.NewReader(compressed))
	if err != nil {
		return "", fmt.Errorf("%w: %v", ErrInvalidBlobRef, err)
	}
	defer func() { _ = gz.Close() }()
	raw, err := io.ReadAll(io.LimitReader(gz, maxUncompressed+1))
	if err != nil {
		return "", err
	}
	if int64(len(raw)) > maxUncompressed {
		return "", ErrFileTooLarge
	}
	if err := gz.Close(); err != nil {
		return "", fmt.Errorf("%w: %v", ErrInvalidBlobRef, err)
	}
	sum := sha256.Sum256(raw)
	if hex.EncodeToString(sum[:]) != hexHash {
		return "", ErrInvalidBlobRef
	}
	return string(raw), nil
}

func redactText(s string) (string, []string) {
	redacted, findings := crypto.RedactSensitive(s)
	return redacted, mergeUniqueStrings(nil, findings)
}

func redactMetadata(m map[string]string) (map[string]string, []string) {
	if len(m) == 0 {
		return nil, nil
	}
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	out := make(map[string]string, len(m))
	var allFindings []string
	for _, k := range keys {
		rk, kf := crypto.RedactSensitive(k)
		rv, vf := crypto.RedactSensitive(m[k])
		out[rk] = rv
		allFindings = mergeUniqueStrings(allFindings, kf)
		allFindings = mergeUniqueStrings(allFindings, vf)
	}
	return out, allFindings
}
