//go:build windows

package policy

import (
	"path/filepath"
	"strings"
)

// validateLocalPathOS rejects relative paths, NUL, UNC (`\\server\share`),
// extended-length/device (`\\?\`, `\\.\`) and drive-relative paths.
func validateLocalPathOS(localPath string) *FileError {
	if !filepath.IsAbs(localPath) {
		return fileErr("file_outside_allowed_dir", "local_path must be absolute")
	}
	if strings.ContainsRune(localPath, 0) {
		return fileErr("file_outside_allowed_dir", "local_path contains NUL")
	}
	if strings.HasPrefix(localPath, `\\`) {
		return fileErr("file_outside_allowed_dir", "UNC/device paths are not allowed")
	}
	if strings.HasPrefix(localPath, `/`) || strings.HasPrefix(localPath, `\`) {
		return fileErr("file_outside_allowed_dir", "root-relative paths are not allowed")
	}
	vol := filepath.VolumeName(localPath)
	if len(vol) != 2 || vol[1] != ':' {
		return fileErr("file_outside_allowed_dir", "local_path must use a drive letter")
	}
	return nil
}
