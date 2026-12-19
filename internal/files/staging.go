// Package files handles per-request staging for uploads and downloads and
// atomic delivery into the configured download root (R-ADV-4).
package files

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
)

var safeIDSegment = regexp.MustCompile(`^[A-Za-z0-9_-]+$`)

// SafeSegment validates a request/session id used as a path component.
func SafeSegment(id string) error {
	if id == "" || len(id) > 128 || !safeIDSegment.MatchString(id) {
		return fmt.Errorf("invalid path segment")
	}
	return nil
}

// StageUpload copies a validated upload file into a per-request staging
// directory (0600 file, 0700 dir) and returns the staged path and SHA-256.
func StageUpload(dataDir, requestID string, upload policy.UploadFile) (stagedPath, sha256Hex string, cleanup func(), err error) {
	if err := SafeSegment(requestID); err != nil {
		return "", "", nil, err
	}
	dir := filepath.Join(dataDir, "tmp", requestID)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", "", nil, err
	}
	cleanup = func() { _ = os.RemoveAll(dir) }
	name := policy.SanitizeDownloadName(upload.Basename, 1)
	stagedPath = filepath.Join(dir, name)
	src, err := os.Open(upload.RealPath)
	if err != nil {
		cleanup()
		return "", "", nil, err
	}
	defer src.Close()
	dst, err := os.OpenFile(stagedPath, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o600)
	if err != nil {
		cleanup()
		return "", "", nil, err
	}
	hasher := sha256.New()
	written, copyErr := io.Copy(io.MultiWriter(dst, hasher), src)
	closeErr := dst.Close()
	if copyErr != nil || closeErr != nil {
		cleanup()
		if copyErr != nil {
			return "", "", nil, copyErr
		}
		return "", "", nil, closeErr
	}
	if written != upload.SizeBytes {
		cleanup()
		return "", "", nil, fmt.Errorf("file changed while staging (expected %d bytes, copied %d)", upload.SizeBytes, written)
	}
	return stagedPath, hex.EncodeToString(hasher.Sum(nil)), cleanup, nil
}

// PrepareDownloadStaging creates the per-request staging directory for a
// download and returns the staging file path (not created yet).
func PrepareDownloadStaging(dataDir, requestID string) (stagingDir, stagingFile string, err error) {
	if err := SafeSegment(requestID); err != nil {
		return "", "", err
	}
	stagingDir = filepath.Join(dataDir, "tmp", requestID)
	if err := os.MkdirAll(stagingDir, 0o700); err != nil {
		return "", "", err
	}
	return stagingDir, filepath.Join(stagingDir, "download.bin"), nil
}

// DeliverDownload atomically moves a completed staging file into
// <downloadRoot>/<sessionID>/<sanitised-unique-name>. It never writes outside
// the session directory.
func DeliverDownload(stagingFile, stagingDir, downloadRoot, sessionID, suggestedName string) (name, relativePath string, sizeBytes int64, sha256Hex string, err error) {
	if err := SafeSegment(sessionID); err != nil {
		return "", "", 0, "", fmt.Errorf("invalid session id")
	}
	info, err := os.Stat(stagingFile)
	if err != nil {
		return "", "", 0, "", err
	}
	if !info.Mode().IsRegular() {
		return "", "", 0, "", fmt.Errorf("staged download is not a regular file")
	}
	if err := os.MkdirAll(downloadRoot, 0o700); err != nil {
		return "", "", 0, "", err
	}
	targetDir := filepath.Join(downloadRoot, sessionID)
	if err := os.MkdirAll(targetDir, 0o700); err != nil {
		return "", "", 0, "", err
	}
	name, err = policy.UniqueDownloadName(targetDir, suggestedName)
	if err != nil {
		return "", "", 0, "", err
	}
	targetPath := filepath.Join(targetDir, name)
	if err := os.Rename(stagingFile, targetPath); err != nil {
		// Cross-device fallback: copy into a temp file in the target directory
		// then rename atomically.
		tmp, tmpErr := os.CreateTemp(targetDir, ".deliver-*")
		if tmpErr != nil {
			return "", "", 0, "", err
		}
		tmpPath := tmp.Name()
		_ = tmp.Close()
		_ = os.Chmod(tmpPath, 0o600)
		if copyErr := copyFile(stagingFile, tmpPath); copyErr != nil {
			_ = os.Remove(tmpPath)
			return "", "", 0, "", err
		}
		if renameErr := os.Rename(tmpPath, targetPath); renameErr != nil {
			_ = os.Remove(tmpPath)
			return "", "", 0, "", err
		}
		_ = os.Remove(stagingFile)
	}
	data, err := os.ReadFile(targetPath)
	if err != nil {
		return "", "", 0, "", err
	}
	sum := sha256.Sum256(data)
	if stagingDir != "" {
		_ = os.RemoveAll(stagingDir)
	}
	return name, sessionID + "/" + name, int64(len(data)), hex.EncodeToString(sum[:]), nil
}

func copyFile(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_WRONLY|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		_ = out.Close()
		return err
	}
	return out.Close()
}

// ScheduleCleanup removes dir after delay (used to clean up late writes that
// may recreate files in a cancelled request's staging directory).
//
// Callers must only schedule cleanup after the request has finished
// (success, failure or cancellation); starting this timer before a runtime op
// can delete a staging directory or file that is still in use.
func ScheduleCleanup(dir string, delay time.Duration) *time.Timer {
	if dir == "" {
		return nil
	}
	if delay <= 0 {
		delay = time.Second
	}
	return time.AfterFunc(delay, func() { _ = os.RemoveAll(dir) })
}

// ErrNoFile is returned when a download produced no staged file.
var ErrNoFile = errors.New("download produced no file")
