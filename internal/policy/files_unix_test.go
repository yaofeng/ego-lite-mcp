//go:build unix

package policy

import (
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
)

func TestResolveUploadPath(t *testing.T) {
	base := t.TempDir()
	root := filepath.Join(base, "uploads")
	sibling := filepath.Join(base, "uploads-evil")
	if err := os.MkdirAll(root, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(sibling, 0o700); err != nil {
		t.Fatal(err)
	}
	write := func(p string, data []byte) string {
		if err := os.WriteFile(p, data, 0o600); err != nil {
			t.Fatal(err)
		}
		return p
	}
	inside := write(filepath.Join(root, "ok.txt"), []byte("hello"))
	empty := write(filepath.Join(root, "empty.bin"), nil)
	outside := write(filepath.Join(base, "outside.txt"), []byte("secret"))
	siblingFile := write(filepath.Join(sibling, "evil.txt"), []byte("evil"))
	symlinkFile := filepath.Join(root, "link-out.txt")
	if err := os.Symlink(outside, symlinkFile); err != nil {
		t.Fatal(err)
	}
	dirLink := filepath.Join(root, "dir-link")
	if err := os.Symlink(sibling, dirLink); err != nil {
		t.Fatal(err)
	}
	fifo := filepath.Join(root, "pipe")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	roots := []string{root}
	const maxBytes = 100

	t.Run("allowed_inside_root", func(t *testing.T) {
		got, err := ResolveUploadPath(inside, roots, maxBytes)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		wantReal, evalErr := filepath.EvalSymlinks(inside)
		if evalErr != nil {
			t.Fatalf("EvalSymlinks(inside): %v", evalErr)
		}
		if got.Basename != "ok.txt" || got.RootLabel != "uploads" || got.SizeBytes != 5 || got.RealPath != wantReal {
			t.Errorf("unexpected resolved file: %+v (want real path %s)", got, wantReal)
		}
	})
	t.Run("zero_byte_allowed", func(t *testing.T) {
		if _, err := ResolveUploadPath(empty, roots, maxBytes); err != nil {
			t.Errorf("0-byte file rejected: %v", err)
		}
	})
	cases := []struct {
		name  string
		path  string
		roots []string
		max   int64
		code  string
	}{
		{"dotdot_escape", filepath.Join(root, "..", "outside.txt"), roots, maxBytes, "file_outside_allowed_dir"},
		{"prefix_similar_dir", siblingFile, roots, maxBytes, "file_outside_allowed_dir"},
		{"symlink_file_escape", symlinkFile, roots, maxBytes, "file_outside_allowed_dir"},
		{"symlink_dir_escape", filepath.Join(dirLink, "evil.txt"), roots, maxBytes, "file_outside_allowed_dir"},
		{"directory", root, roots, maxBytes, "file_not_regular"},
		{"fifo", fifo, roots, maxBytes, "file_not_regular"},
		{"missing", filepath.Join(root, "missing.txt"), roots, maxBytes, "file_not_found"},
		{"too_large", inside, roots, 4, "file_too_large"},
		{"roots_empty", inside, nil, maxBytes, "file_roots_not_configured"},
		{"root_missing", inside, []string{filepath.Join(base, "no-such-root")}, maxBytes, "file_root_unavailable"},
		{"relative_path", "relative/file.txt", roots, maxBytes, "file_outside_allowed_dir"},
		{"nul_path", inside + "\x00.txt", roots, maxBytes, "file_outside_allowed_dir"},
		{"unc_path", `\\server\share\file.txt`, roots, maxBytes, "file_outside_allowed_dir"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := ResolveUploadPath(tc.path, tc.roots, tc.max)
			if err == nil {
				t.Fatalf("expected error %s, got nil", tc.code)
			}
			if err.Code != tc.code {
				t.Errorf("code = %q, want %q (%v)", err.Code, tc.code, err)
			}
		})
	}
}

func TestSanitizeDownloadName(t *testing.T) {
	cases := []struct {
		raw      string
		fallback int
		want     string
	}{
		{"../../evil", 1, "evil"},
		{`..\..\evil.txt`, 1, "evil.txt"},
		{"a/b.txt", 1, "b.txt"},
		{"CON.txt", 1, "_CON.txt"},
		{"con", 1, "_con"},
		{"LPT1.log", 1, "_LPT1.log"},
		{"bad\x00\x01\x1fname.txt", 1, "badname.txt"},
		{`bad<>:"|?*name.txt`, 1, "bad_______name.txt"},
		{"name...   ", 1, "name"},
		{"", 1, "download-1.bin"},
		{".", 2, "download-2.bin"},
		{"..", 3, "download-3.bin"},
		{"/", 1, "download-1.bin"},
		{strings.Repeat("a", 200) + ".txt", 1, strings.Repeat("a", 124) + ".txt"},
		{"report.pdf", 1, "report.pdf"},
		{"..\\..\\CON.txt", 1, "_CON.txt"},
	}
	for _, tc := range cases {
		got := SanitizeDownloadName(tc.raw, tc.fallback)
		if got != tc.want {
			t.Errorf("SanitizeDownloadName(%q, %d) = %q, want %q", tc.raw, tc.fallback, got, tc.want)
		}
		if strings.Contains(got, "..") || strings.ContainsAny(got, `/\`) {
			t.Errorf("sanitized name contains path traversal or separator: %q", got)
		}
		if len([]rune(got)) > 128 {
			t.Errorf("sanitized name exceeds 128 chars: %d", len([]rune(got)))
		}
	}
}

func TestSanitizeDownloadNameCollisions(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "report.pdf"), []byte("1"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "report (2).pdf"), []byte("2"), 0o600); err != nil {
		t.Fatal(err)
	}
	got, err := UniqueDownloadName(dir, "report.pdf")
	if err != nil {
		t.Fatalf("UniqueDownloadName: %v", err)
	}
	if got != "report (3).pdf" {
		t.Errorf("conflict name = %q, want report (3).pdf", got)
	}
	if err := os.WriteFile(filepath.Join(dir, "download-1.bin"), []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	got2, err := UniqueDownloadName(dir, "")
	if err != nil {
		t.Fatalf("UniqueDownloadName empty: %v", err)
	}
	if got2 != "download-2.bin" {
		t.Errorf("empty name collision = %q, want download-2.bin", got2)
	}
	got3, err := UniqueDownloadName(dir, "../../escape.txt")
	if err != nil {
		t.Fatalf("UniqueDownloadName traversal: %v", err)
	}
	if got3 != "escape.txt" {
		t.Errorf("traversal name = %q, want escape.txt", got3)
	}
}
