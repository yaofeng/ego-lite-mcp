// Command testpage serves the local loopback test pages used by adapter and
// end-to-end checks. It only listens on loopback by default.
package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"
)

func newHandler(dir string) (http.Handler, error) {
	info, err := os.Stat(dir)
	if err != nil {
		return nil, fmt.Errorf("testpage dir %q: %w", dir, err)
	}
	if !info.IsDir() {
		return nil, fmt.Errorf("testpage dir %q is not a directory", dir)
	}
	if _, err := os.Stat(filepath.Join(dir, "index.html")); err != nil {
		return nil, fmt.Errorf("testpage dir %q missing index.html: %w", dir, err)
	}
	return http.FileServer(http.Dir(dir)), nil
}

func defaultFixtureDir() string {
	candidates := []string{filepath.Join("testdata", "testpage")}
	if exe, err := os.Executable(); err == nil {
		exeDir := filepath.Dir(exe)
		candidates = append(candidates,
			filepath.Join(exeDir, "testdata", "testpage"),
			filepath.Join(exeDir, "..", "testdata", "testpage"),
		)
	}
	for _, dir := range candidates {
		if info, err := os.Stat(filepath.Join(dir, "index.html")); err == nil && !info.IsDir() {
			return dir
		}
	}
	return candidates[0]
}

func main() {
	addr := flag.String("addr", "127.0.0.1:47391", "loopback listen address")
	dir := flag.String("dir", "", "directory containing testpage fixtures (default: testdata/testpage)")
	flag.Parse()

	fixtureDir := *dir
	if fixtureDir == "" {
		fixtureDir = defaultFixtureDir()
	}
	handler, err := newHandler(fixtureDir)
	if err != nil {
		log.Fatalf("testpage: %v", err)
	}

	ln, err := net.Listen("tcp", *addr)
	if err != nil {
		log.Fatalf("testpage: listen %s: %v", *addr, err)
	}
	url := "http://" + ln.Addr().String() + "/index.html"
	srv := &http.Server{Handler: handler, ReadHeaderTimeout: 5 * time.Second}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	go func() {
		<-ctx.Done()
		shutdownCtx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		_ = srv.Shutdown(shutdownCtx)
	}()

	fmt.Printf("testpage listening on %s (dir=%s)\n", url, fixtureDir)
	if err := srv.Serve(ln); err != nil && !errors.Is(err, http.ErrServerClosed) {
		log.Fatalf("testpage: serve: %v", err)
	}
}
