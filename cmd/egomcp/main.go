// Command egomcp is the Go sidecar of EgoLite MCP. For M0/S1 it implements
// the NDJSON control protocol over stdin/stdout, tracks child process trees
// and shuts down cleanly on `system.shutdown`, stdin EOF (the GUI died) or a
// termination signal. M1 extends the same process with the MCP server, store,
// policy and audit layers.
package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"os/signal"
	"runtime"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/buildinfo"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/ipc"
)

const (
	probeMarker         = "__EGOMCP_RESULT__:probe"
	defaultProbeTimeout = 10 * time.Second
	handlerDrainGrace   = 1200 * time.Millisecond
)

type server struct {
	egoPath string
	runner  *ego.ExecRunner
	started time.Time

	outMu sync.Mutex
	out   *bufio.Writer

	seq atomic.Uint64

	wg           sync.WaitGroup
	shutdownOnce sync.Once
	shutdownCh   chan struct{}
}

func newServer(egoPath string, stdout io.Writer) *server {
	s := &server{
		egoPath:    egoPath,
		started:    time.Now(),
		out:        bufio.NewWriter(stdout),
		shutdownCh: make(chan struct{}),
	}
	if egoPath != "" {
		s.runner = ego.NewExecRunner(egoPath)
	}
	return s
}

func (s *server) writeLine(v any) {
	line, err := ipc.EncodeLine(v)
	if err != nil {
		fmt.Fprintf(os.Stderr, "egomcp: encode ipc frame: %v\n", err)
		return
	}
	s.outMu.Lock()
	defer s.outMu.Unlock()
	if _, err := s.out.Write(line); err != nil {
		fmt.Fprintf(os.Stderr, "egomcp: write stdout: %v\n", err)
		return
	}
	if err := s.out.Flush(); err != nil {
		fmt.Fprintf(os.Stderr, "egomcp: flush stdout: %v\n", err)
	}
}

func (s *server) emit(name string, data any) {
	seq := s.seq.Add(1)
	s.writeLine(ipc.NewEvent(seq, name, data))
}

func (s *server) requestShutdown() {
	s.shutdownOnce.Do(func() { close(s.shutdownCh) })
}

func (s *server) beginShutdown() {
	if s.runner != nil {
		if n := s.runner.KillAll(); n > 0 {
			fmt.Fprintf(os.Stderr, "egomcp: killed %d child process tree(s) on shutdown\n", n)
		}
	}
}

func (s *server) waitHandlers() {
	done := make(chan struct{})
	go func() {
		s.wg.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(handlerDrainGrace):
		fmt.Fprintln(os.Stderr, "egomcp: handler drain timed out; exiting")
	}
}

func (s *server) handleLine(line []byte) {
	req, apiErr := ipc.DecodeRequest(line)
	if apiErr != nil {
		var probe struct {
			ID uint64 `json:"id"`
		}
		_ = json.Unmarshal(bytes.TrimSpace(line), &probe)
		s.writeLine(ipc.NewErrorResponse(probe.ID, apiErr.Code, apiErr.Message))
		return
	}
	s.wg.Add(1)
	go func() {
		defer s.wg.Done()
		result, err := s.dispatch(req)
		if err != nil {
			s.writeLine(ipc.NewErrorResponse(req.ID, err.Code, err.Message))
			return
		}
		s.writeLine(ipc.NewOKResponse(req.ID, result))
		if req.Method == "system.shutdown" {
			s.requestShutdown()
		}
	}()
}

func (s *server) dispatch(req ipc.Request) (any, *ipc.Error) {
	switch req.Method {
	case "system.status":
		return s.status(), nil
	case "system.echo":
		if len(bytes.TrimSpace(req.Params)) == 0 {
			return map[string]any{}, nil
		}
		return json.RawMessage(req.Params), nil
	case "system.probe_child":
		return s.probeChild(req.Params)
	case "system.cancel_children":
		killed := 0
		if s.runner != nil {
			killed = s.runner.KillAll()
		}
		return map[string]any{"killed": killed}, nil
	case "system.shutdown":
		return map[string]any{"stopping": true}, nil
	default:
		return nil, &ipc.Error{Code: "method_not_found", Message: "unknown method: " + req.Method}
	}
}

func (s *server) status() any {
	children := make([]ego.ActiveChild, 0)
	if s.runner != nil {
		children = s.runner.Active()
		sort.Slice(children, func(i, j int) bool { return children[i].PID < children[j].PID })
	}
	info := buildinfo.Current()
	return map[string]any{
		"version":          info.Version,
		"commit":           info.Commit,
		"build_time":       info.BuildTime,
		"pid":              os.Getpid(),
		"uptime_ms":        time.Since(s.started).Milliseconds(),
		"ego_browser_path": s.egoPath,
		"active_children":  len(children),
		"children":         children,
		"go_version":       runtime.Version(),
	}
}

type probeParams struct {
	Op        string            `json:"op"`
	Args      json.RawMessage   `json:"args"`
	Env       map[string]string `json:"env"`
	TimeoutMs int               `json:"timeout_ms"`
}

type probeResult struct {
	ExitCode  int    `json:"exit_code"`
	Duration  int64  `json:"duration_ms"`
	Paused    bool   `json:"paused"`
	TimedOut  bool   `json:"timed_out"`
	Canceled  bool   `json:"canceled"`
	Stdout    string `json:"stdout"`
	Stderr    string `json:"stderr"`
	ChildPID  int    `json:"child_pid"`
	MarkerHit bool   `json:"marker_hit"`
}

func jsonStringLiteral(s string) string {
	data, _ := json.Marshal(s)
	return string(data)
}

// renderProbeScript produces the minimal script fakeego understands. The
// production adapter's escape-safe RenderScript lands in Task 8.
func renderProbeScript(op string, args json.RawMessage) string {
	if op == "" {
		op = "probe"
	}
	trimmed := bytes.TrimSpace(args)
	if len(trimmed) == 0 {
		trimmed = []byte("{}")
	}
	return fmt.Sprintf(
		"const __EGOMCP_OP = %s;\nconst __EGOMCP_ARGS = %s;\nconst __EGOMCP_MARKER = %s;\n",
		jsonStringLiteral(op), string(trimmed), jsonStringLiteral(probeMarker),
	)
}

func (s *server) probeChild(raw json.RawMessage) (any, *ipc.Error) {
	if s.runner == nil {
		return nil, &ipc.Error{
			Code:    "ego_unavailable",
			Message: "EGOMCP_EGO_BROWSER_PATH is not configured",
		}
	}
	var params probeParams
	if len(bytes.TrimSpace(raw)) > 0 {
		if err := json.Unmarshal(raw, &params); err != nil {
			return nil, &ipc.Error{Code: "invalid_params", Message: "invalid probe params: " + err.Error()}
		}
	}
	trimmedArgs := bytes.TrimSpace(params.Args)
	if len(trimmedArgs) == 0 {
		trimmedArgs = []byte("{}")
	}
	if !json.Valid(trimmedArgs) {
		return nil, &ipc.Error{Code: "invalid_params", Message: "args must be valid JSON"}
	}
	timeout := defaultProbeTimeout
	if params.TimeoutMs > 0 {
		timeout = time.Duration(params.TimeoutMs) * time.Millisecond
	}
	env := make([]string, 0, len(params.Env))
	keys := make([]string, 0, len(params.Env))
	for k := range params.Env {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		env = append(env, k+"="+params.Env[k])
	}
	op := params.Op
	if op == "" {
		op = "probe"
	}
	script := renderProbeScript(op, trimmedArgs)
	res, err := s.runner.Run(context.Background(), script, ego.RunOptions{
		Timeout: timeout,
		Env:     env,
		Label:   op,
	})
	if err != nil {
		return nil, &ipc.Error{Code: "ego_run_failed", Message: err.Error()}
	}
	stderrText := string(res.Stderr)
	return probeResult{
		ExitCode:  res.ExitCode,
		Duration:  res.DurationMs,
		Paused:    res.PauseDetected,
		TimedOut:  res.TimedOut,
		Canceled:  res.Canceled,
		Stdout:    string(res.Stdout),
		Stderr:    stderrText,
		ChildPID:  res.PID,
		MarkerHit: strings.Contains(stderrText, probeMarker),
	}, nil
}

func run(egoPath string, stdin io.Reader, stdout io.Writer, sigCh <-chan os.Signal) int {
	s := newServer(egoPath, stdout)
	info := buildinfo.Current()
	s.emit("service.started", map[string]any{
		"version": info.Version,
		"pid":     os.Getpid(),
	})

	lines := make(chan []byte)
	go func() {
		scanner := bufio.NewScanner(stdin)
		scanner.Buffer(make([]byte, 0, 64*1024), 4*1024*1024)
		for scanner.Scan() {
			line := append([]byte(nil), scanner.Bytes()...)
			lines <- line
		}
		if err := scanner.Err(); err != nil {
			fmt.Fprintf(os.Stderr, "egomcp: stdin read error: %v\n", err)
		}
		close(lines)
	}()

	for {
		select {
		case line, ok := <-lines:
			if !ok {
				// stdin closed: the GUI exited or was killed.
				fmt.Fprintln(os.Stderr, "egomcp: stdin EOF; shutting down")
				s.beginShutdown()
				s.waitHandlers()
				return 0
			}
			s.handleLine(line)
		case <-s.shutdownCh:
			s.beginShutdown()
			s.waitHandlers()
			return 0
		case sig := <-sigCh:
			fmt.Fprintf(os.Stderr, "egomcp: signal %v; shutting down\n", sig)
			s.beginShutdown()
			s.waitHandlers()
			return 0
		}
	}
}

func main() {
	egoPath := flag.String("ego-browser", os.Getenv("EGOMCP_EGO_BROWSER_PATH"), "path to the ego-browser executable")
	showVersion := flag.Bool("version", false, "print version and exit")
	flag.Parse()
	if *showVersion {
		info := buildinfo.Current()
		fmt.Printf("egomcp %s (commit %s, built %s)\n", info.Version, info.Commit, info.BuildTime)
		return
	}
	sigCh := make(chan os.Signal, 2)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(sigCh)
	os.Exit(run(*egoPath, os.Stdin, os.Stdout, sigCh))
}
