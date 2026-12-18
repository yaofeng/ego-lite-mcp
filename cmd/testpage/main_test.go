package main

import (
	"io"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func fixtureDir(t *testing.T) string {
	t.Helper()
	_, file, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("runtime.Caller failed")
	}
	return filepath.Join(filepath.Dir(file), "..", "..", "testdata", "testpage")
}

func TestTestpageServesFixtures(t *testing.T) {
	handler, err := newHandler(fixtureDir(t))
	if err != nil {
		t.Fatalf("newHandler: %v", err)
	}
	srv := httptest.NewServer(handler)
	defer srv.Close()

	cases := []struct {
		path string
		want []string
	}{
		{
			path: "/index.html",
			want: []string{
				`id="start-btn"`, `id="count"`, `id="async"`, `id="status"`,
				`id="name-input"`, `id="submit-btn"`, `id="greeting"`,
				`id="iframe"`, `id="page2-link"`, `id="redirect-localhost"`,
				`id="external-link"`, `frame.html`, `page2.html`,
			},
		},
		{path: "/frame.html", want: []string{`id="frame-btn"`, `id="frame-text"`}},
		{path: "/page2.html", want: []string{`id="page2-heading"`, `id="back-link"`}},
	}
	for _, tc := range cases {
		resp, err := http.Get(srv.URL + tc.path)
		if err != nil {
			t.Fatalf("GET %s: %v", tc.path, err)
		}
		body, _ := io.ReadAll(resp.Body)
		resp.Body.Close()
		if resp.StatusCode != http.StatusOK {
			t.Errorf("GET %s status = %d, want 200", tc.path, resp.StatusCode)
		}
		text := string(body)
		for _, want := range tc.want {
			if !strings.Contains(text, want) {
				t.Errorf("%s missing %q", tc.path, want)
			}
		}
	}

	resp, err := http.Get(srv.URL + "/does-not-exist.html")
	if err != nil {
		t.Fatalf("GET missing: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusNotFound {
		t.Errorf("GET missing status = %d, want 404", resp.StatusCode)
	}
}

func TestNewHandlerRejectsMissingDir(t *testing.T) {
	if _, err := newHandler(filepath.Join(t.TempDir(), "absent")); err == nil {
		t.Fatal("newHandler accepted a missing directory")
	}
}
