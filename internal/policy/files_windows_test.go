//go:build windows

package policy

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestResolveUploadPathWindows(t *testing.T) {
	base := t.TempDir()
	root := filepath.Join(base, "uploads")
	if err := os.MkdirAll(root, 0o700); err != nil {
		t.Fatal(err)
	}
	inside := filepath.Join(root, "ok.txt")
	if err := os.WriteFile(inside, []byte("hi"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got, err := ResolveUploadPath(inside, []string{root}, 100); err != nil {
		t.Errorf("inside path rejected: %v", err)
	} else if got.Basename != "ok.txt" {
		t.Errorf("basename = %q", got.Basename)
	}
	// Case-insensitive drive/path is accepted on Windows.
	upper := strings.ToUpper(inside[:2]) + inside[2:]
	if _, err := ResolveUploadPath(upper, []string{root}, 100); err != nil {
		t.Errorf("case variant of inside path rejected: %v", err)
	}
	cases := []struct {
		name string
		path string
		code string
	}{
		{"unc", `\\server\share\file.txt`, "file_outside_allowed_dir"},
		{"extended_length", `\\?\C:\Windows\win.ini`, "file_outside_allowed_dir"},
		{"device", `\\.\COM1`, "file_outside_allowed_dir"},
		{"drive_relative", `C:file.txt`, "file_outside_allowed_dir"},
		{"root_relative", `\Windows\win.ini`, "file_outside_allowed_dir"},
		{"relative", `uploads\ok.txt`, "file_outside_allowed_dir"},
		{"nul", inside + "\x00", "file_outside_allowed_dir"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := ResolveUploadPath(tc.path, []string{root}, 100)
			if err == nil || err.Code != tc.code {
				t.Errorf("ResolveUploadPath(%q) = %v, want %s", tc.path, err, tc.code)
			}
		})
	}
}

func TestSanitizeDownloadNameWindowsReserved(t *testing.T) {
	for raw, want := range map[string]string{
		"CON.txt":     "_CON.txt",
		"nul":         "_nul",
		"COM1":        "_COM1",
		"LPT9.log":    "_LPT9.log",
		"con.foo.bar": "_con.foo.bar",
	} {
		if got := SanitizeDownloadName(raw, 1); got != want {
			t.Errorf("SanitizeDownloadName(%q) = %q, want %q", raw, got, want)
		}
	}
}
