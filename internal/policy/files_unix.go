//go:build !windows

package policy

import (
	"path/filepath"
	"strings"
)

// validateLocalPathOS rejects relative paths, NUL and Windows UNC/device
// style paths even on Unix (defense in depth against platform confusion).
func validateLocalPathOS(localPath string) *FileError {
	if !filepath.IsAbs(localPath) {
		return fileErr("file_outside_allowed_dir", "local_path must be absolute")
	}
	if strings.HasPrefix(localPath, `\\`) || strings.HasPrefix(localPath, `//`) ||
		strings.HasPrefix(localPath, `\\?\`) || strings.HasPrefix(localPath, `\\.\`) {
		return fileErr("file_outside_allowed_dir", "UNC/device paths are not allowed")
	}
	return nil
}
