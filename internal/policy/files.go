package policy

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"unicode"
)

// FileError is a structured file policy error (R-ADV-4).
type FileError struct {
	Code    string
	Message string
}

func (e *FileError) Error() string { return e.Code + ": " + e.Message }

func fileErr(code, message string) *FileError { return &FileError{Code: code, Message: message} }

// UploadFile is the resolved, validated local file ready for staging.
type UploadFile struct {
	RealPath  string
	Root      string
	RootLabel string
	Basename  string
	SizeBytes int64
}

// ResolveUploadPath validates localPath against upload_roots and size limits:
// absolute path only, no NUL/UNC/device paths, symlinks resolved for both the
// file and roots, real path must live inside a configured root, regular file,
// size <= maxBytes.
func ResolveUploadPath(localPath string, roots []string, maxBytes int64) (UploadFile, *FileError) {
	if len(roots) == 0 {
		return UploadFile{}, fileErr("file_roots_not_configured", "no upload roots configured")
	}
	if localPath == "" || strings.ContainsRune(localPath, 0) {
		return UploadFile{}, fileErr("file_outside_allowed_dir", "invalid local_path")
	}
	if err := validateLocalPathOS(localPath); err != nil {
		return UploadFile{}, err
	}
	if maxBytes <= 0 {
		maxBytes = 100 << 20
	}
	// Validate configured roots first: a removed/unavailable root is reported
	// as file_root_unavailable (including for requests that were queued before
	// the directory disappeared).
	type resolvedRoot struct {
		real  string
		label string
	}
	resolvedRoots := make([]resolvedRoot, 0, len(roots))
	for _, root := range roots {
		if root == "" || !filepath.IsAbs(root) {
			continue
		}
		realRoot, err := filepath.EvalSymlinks(root)
		if err != nil {
			continue
		}
		rootInfo, err := os.Stat(realRoot)
		if err != nil || !rootInfo.IsDir() {
			continue
		}
		label := filepath.Base(root)
		if label == "" || label == "." || label == string(filepath.Separator) {
			label = "root"
		}
		resolvedRoots = append(resolvedRoots, resolvedRoot{real: realRoot, label: label})
	}
	if len(resolvedRoots) == 0 {
		return UploadFile{}, fileErr("file_root_unavailable", "configured upload root is unavailable")
	}

	realPath, err := filepath.EvalSymlinks(localPath)
	if err != nil {
		if os.IsNotExist(err) {
			return UploadFile{}, fileErr("file_not_found", "file does not exist")
		}
		return UploadFile{}, fileErr("file_not_found", "file cannot be resolved")
	}
	info, err := os.Stat(realPath)
	if err != nil {
		if os.IsNotExist(err) {
			return UploadFile{}, fileErr("file_not_found", "file does not exist")
		}
		return UploadFile{}, fileErr("file_not_found", "file cannot be read")
	}
	if !info.Mode().IsRegular() {
		return UploadFile{}, fileErr("file_not_regular", "path is not a regular file")
	}
	matched := -1
	for i, root := range resolvedRoots {
		if pathWithinRoot(root.real, realPath) {
			matched = i
			break
		}
	}
	if matched < 0 {
		return UploadFile{}, fileErr("file_outside_allowed_dir", "file is outside the allowed upload roots")
	}
	if info.Size() > maxBytes {
		return UploadFile{}, fileErr("file_too_large", fmt.Sprintf("file size %d exceeds limit %d", info.Size(), maxBytes))
	}
	root := resolvedRoots[matched]
	return UploadFile{
		RealPath:  realPath,
		Root:      root.real,
		RootLabel: root.label,
		Basename:  filepath.Base(realPath),
		SizeBytes: info.Size(),
	}, nil
}

func pathWithinRoot(realRoot, realPath string) bool {
	rel, err := filepath.Rel(realRoot, realPath)
	if err != nil {
		return false
	}
	if rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) || filepath.IsAbs(rel) {
		return false
	}
	return true
}

var windowsReservedNames = map[string]bool{
	"CON": true, "PRN": true, "AUX": true, "NUL": true,
	"COM1": true, "COM2": true, "COM3": true, "COM4": true, "COM5": true,
	"COM6": true, "COM7": true, "COM8": true, "COM9": true,
	"LPT1": true, "LPT2": true, "LPT3": true, "LPT4": true, "LPT5": true,
	"LPT6": true, "LPT7": true, "LPT8": true, "LPT9": true,
}

// SanitizeDownloadName applies the R-ADV-4 download filename rules. fallback is
// used when no usable name remains (`download-<fallback>.bin`).
func SanitizeDownloadName(raw string, fallback int) string {
	if fallback <= 0 {
		fallback = 1
	}
	// Treat both slash types as path separators; take the final segment.
	normalized := strings.ReplaceAll(raw, "\\", "/")
	if idx := strings.LastIndex(normalized, "/"); idx >= 0 {
		normalized = normalized[idx+1:]
	}
	// Remove control characters.
	var b strings.Builder
	for _, r := range normalized {
		if r < 0x20 || r == 0x7f || unicode.IsControl(r) {
			continue
		}
		switch r {
		case '<', '>', ':', '"', '|', '?', '*':
			b.WriteRune('_')
		default:
			b.WriteRune(r)
		}
	}
	name := strings.TrimRight(b.String(), ". ")
	if name == "" || name == "." || name == ".." {
		return fmt.Sprintf("download-%d.bin", fallback)
	}
	// Windows reserved device names (case-insensitive, also with extension).
	stem := name
	if dot := strings.IndexByte(stem, '.'); dot >= 0 {
		stem = stem[:dot]
	}
	if windowsReservedNames[strings.ToUpper(strings.TrimRight(stem, " "))] {
		name = "_" + name
	}
	name = truncatePreserveExt(name, 128)
	name = strings.TrimRight(name, ". ")
	if name == "" || name == "." || name == ".." {
		return fmt.Sprintf("download-%d.bin", fallback)
	}
	return name
}

func truncatePreserveExt(name string, maxRunes int) string {
	runes := []rune(name)
	if len(runes) <= maxRunes {
		return name
	}
	ext := filepath.Ext(name)
	extRunes := []rune(ext)
	if len(extRunes) >= maxRunes {
		return string(runes[:maxRunes])
	}
	baseRunes := []rune(strings.TrimSuffix(name, ext))
	keep := maxRunes - len(extRunes)
	if keep <= 0 {
		return string(extRunes[:maxRunes])
	}
	if len(baseRunes) > keep {
		baseRunes = baseRunes[:keep]
	}
	return string(baseRunes) + string(extRunes)
}

// UniqueDownloadName sanitises raw and resolves collisions inside dir by
// appending " (2)", " (3)", ... (or incrementing download-<n>.bin).
func UniqueDownloadName(dir, raw string) (string, error) {
	exists := func(name string) bool {
		_, err := os.Lstat(filepath.Join(dir, name))
		return err == nil
	}
	base := SanitizeDownloadName(raw, 1)
	if strings.HasPrefix(base, "download-") && strings.HasSuffix(base, ".bin") && !exists(base) {
		return base, nil
	}
	if !exists(base) {
		return base, nil
	}
	ext := filepath.Ext(base)
	stem := strings.TrimSuffix(base, ext)
	// Numbered fallback for empty/generic names: download-2.bin, download-3.bin...
	if strings.HasPrefix(base, "download-") && strings.HasSuffix(base, ".bin") {
		for n := 2; n < 10000; n++ {
			candidate := fmt.Sprintf("download-%d.bin", n)
			if !exists(candidate) {
				return candidate, nil
			}
		}
	}
	for n := 2; n < 10000; n++ {
		candidate := fmt.Sprintf("%s (%d)%s", stem, n, ext)
		if len([]rune(candidate)) > 128 {
			candidate = truncatePreserveExt(fmt.Sprintf("%s (%d)%s", stem, n, ext), 128)
		}
		if !exists(candidate) {
			return candidate, nil
		}
	}
	return "", fmt.Errorf("could not allocate a unique download name")
}
