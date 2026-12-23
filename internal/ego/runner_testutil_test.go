package ego

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

const (
	// coldStartWait bounds waits for a freshly built fakeego child to start
	// and reach its ready point. It is intentionally generous: it absorbs
	// cold start and parallel `go test ./...` load and is NOT an assertion
	// about operation latency.
	coldStartWait = 30 * time.Second
)

const probeScript = `const __EGOMCP_OP = "probe";
const __EGOMCP_ARGS = {"k":"v"};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:runner";
`

func buildFakeEgo(t *testing.T) string {
	t.Helper()
	name := "fakeego"
	if runtime.GOOS == "windows" {
		name += ".exe"
	}
	bin := filepath.Join(t.TempDir(), name)
	cmd := exec.Command("go", "build", "-o", bin, "../../testdata/fakeego")
	cmd.Env = append(os.Environ(), "CGO_ENABLED=0")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("build fakeego: %v\n%s", err, out)
	}
	return bin
}

func waitFileInt(t *testing.T, path string, timeout time.Duration) int {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		data, err := os.ReadFile(path)
		if err == nil {
			if pid, convErr := strconv.Atoi(strings.TrimSpace(string(data))); convErr == nil && pid > 0 {
				return pid
			}
		}
		time.Sleep(15 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for pid file %s", path)
	return 0
}

func waitFileContent(t *testing.T, path, want string, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	var lastErr error
	for time.Now().Before(deadline) {
		data, err := os.ReadFile(path)
		if err == nil && string(data) == want {
			return
		}
		lastErr = err
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for %s to contain %q (last err=%v)", path, want, lastErr)
}

func pidFromStderr(t *testing.T, stderr []byte) int {
	t.Helper()
	m := regexp.MustCompile(`\[fakeego\] pid=(\d+)`).FindSubmatch(stderr)
	if m == nil {
		t.Fatalf("no fakeego pid line in stderr: %q", stderr)
	}
	pid, err := strconv.Atoi(string(m[1]))
	if err != nil {
		t.Fatalf("parse fakeego pid: %v", err)
	}
	return pid
}

// readyDeadlineContext has no deadline until readyFile exists. Once readyFile
// appears (child cold start finished), it waits opTimeout and then reports
// context.DeadlineExceeded and closes Done. Tests use it to keep cold-start
// waiting out of the timeout under test.
type readyDeadlineContext struct {
	done    chan struct{}
	mu      sync.Mutex
	err     error
	readyAt time.Time
	ready   bool
}

func newReadyDeadlineContext(readyFile string, opTimeout time.Duration) *readyDeadlineContext {
	c := &readyDeadlineContext{done: make(chan struct{})}
	go func() {
		deadline := time.Now().Add(coldStartWait)
		for {
			if _, err := os.Stat(readyFile); err == nil {
				break
			}
			if time.Now().After(deadline) {
				c.finish(errors.New("fakeego did not reach ready state within cold-start wait"))
				return
			}
			time.Sleep(10 * time.Millisecond)
		}
		c.mu.Lock()
		c.readyAt = time.Now()
		c.ready = true
		c.mu.Unlock()
		time.Sleep(opTimeout)
		c.finish(context.DeadlineExceeded)
	}()
	return c
}

func (c *readyDeadlineContext) finish(err error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.err == nil {
		c.err = err
		close(c.done)
	}
}

func (c *readyDeadlineContext) Done() <-chan struct{} { return c.done }

func (c *readyDeadlineContext) Err() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.err
}

func (c *readyDeadlineContext) Deadline() (time.Time, bool) { return time.Time{}, false }

func (c *readyDeadlineContext) Value(any) any { return nil }

func (c *readyDeadlineContext) ReadyAt() (time.Time, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.readyAt, c.ready
}
