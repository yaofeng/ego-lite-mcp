// Command egosmoke is a self-contained smoke test for an installed EgoLite MCP
// sidecar package. It has no curl/Python dependency: it starts egomcp, waits
// for the service.started event, verifies the IPC status/profiles/key
// lifecycle, exercises the Streamable HTTP /mcp endpoint (2026-07-28
// stateless tools/list + tools/call) with the created key, revokes it, shuts
// the sidecar down cleanly and removes its temporary data directory.
package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
)

type options struct {
	egoMCP     string
	egoBrowser string
	dataDir    string
	keepData   bool
	timeout    time.Duration
	verbose    bool
	out        io.Writer
}

func main() {
	var opts options
	flag.StringVar(&opts.egoMCP, "egomcp", "", "path to egomcp (default: sibling of egosmoke, then PATH)")
	flag.StringVar(&opts.egoBrowser, "ego-browser", "", "path to ego-browser CLI (default: EGOMCP_EGO_BROWSER_PATH, sibling or PATH ego-browser)")
	flag.StringVar(&opts.dataDir, "data-dir", "", "data directory (default: temporary directory removed afterwards)")
	flag.BoolVar(&opts.keepData, "keep-data", false, "keep the temporary data directory")
	flag.DurationVar(&opts.timeout, "timeout", 45*time.Second, "overall smoke timeout")
	flag.BoolVar(&opts.verbose, "v", false, "print sidecar diagnostics")
	flag.Parse()
	opts.out = os.Stdout
	if err := runSmoke(opts); err != nil {
		fmt.Fprintf(os.Stderr, "egosmoke: FAIL: %v\n", err)
		os.Exit(1)
	}
}

func runSmoke(opts options) error {
	if opts.out == nil {
		opts.out = io.Discard
	}
	if opts.timeout <= 0 {
		opts.timeout = 45 * time.Second
	}
	ctx, cancel := context.WithTimeout(context.Background(), opts.timeout)
	defer cancel()

	egomcp, err := resolveEgoMCP(opts.egoMCP)
	if err != nil {
		return err
	}
	egoBrowser, err := resolveEgoBrowser(opts.egoBrowser, egomcp)
	if err != nil {
		return err
	}
	dataDir := opts.dataDir
	tempData := false
	if dataDir == "" {
		dir, err := os.MkdirTemp("", "egomcp-smoke-*")
		if err != nil {
			return fmt.Errorf("create temp data dir: %w", err)
		}
		dataDir = dir
		tempData = true
	}
	defer func() {
		if tempData && !opts.keepData {
			_ = os.RemoveAll(dataDir)
		}
	}()

	port, err := freePort()
	if err != nil {
		return err
	}
	listenAddr := fmt.Sprintf("127.0.0.1:%d", port)
	proc, err := startSidecar(ctx, egomcp, egoBrowser, dataDir, listenAddr, opts.verbose)
	if err != nil {
		return err
	}
	cleanupSidecar := true
	defer func() {
		if cleanupSidecar {
			proc.shutdown(3 * time.Second)
		}
	}()

	started, err := proc.waitEvent(ctx, "service.started")
	if err != nil {
		return fmt.Errorf("wait service.started: %w (%s)", err, proc.stderrText())
	}
	version, _ := started["data"].(map[string]any)["version"].(string)
	if version == "" {
		return fmt.Errorf("service.started event missing version: %v", started)
	}
	pass(opts.out, "ipc.service.started", fmt.Sprintf("version=%s", version))

	statusAny, err := proc.request(ctx, "system.status", map[string]any{})
	if err != nil {
		return fmt.Errorf("system.status: %w", err)
	}
	status, _ := statusAny.(map[string]any)
	url, _ := status["url"].(string)
	if url == "" {
		url = "http://" + listenAddr + "/mcp"
	}
	gotEgo, _ := status["ego_browser_path"].(string)
	if gotEgo == "" {
		return fmt.Errorf("system.status reports empty ego_browser_path")
	}
	pass(opts.out, "ipc.status", fmt.Sprintf("version=%v pid=%v ego_browser=%s url=%s", status["version"], status["pid"], gotEgo, url))

	profilesAny, err := proc.request(ctx, "profiles.list", map[string]any{})
	if err != nil {
		return fmt.Errorf("profiles.list: %w", err)
	}
	profiles, _ := profilesAny.(map[string]any)["profiles"].([]any)
	if len(profiles) == 0 {
		return errors.New("profiles.list returned no runtime profiles (check ego-browser path)")
	}
	profileID := ""
	if p0, ok := profiles[0].(map[string]any); ok {
		profileID, _ = p0["id"].(string)
	}
	if profileID == "" {
		return fmt.Errorf("profiles.list entry missing id: %v", profiles[0])
	}
	pass(opts.out, "ipc.profiles.list", fmt.Sprintf("profiles=%d profile_id=%s", len(profiles), profileID))

	keyResAny, err := proc.request(ctx, "keys.create", map[string]any{
		"name": "egosmoke", "profile": profileID,
	})
	if err != nil {
		return fmt.Errorf("keys.create: %w", err)
	}
	keyRes, _ := keyResAny.(map[string]any)
	token, _ := keyRes["token"].(string)
	keyMap, _ := keyRes["key"].(map[string]any)
	keyID, _ := keyMap["id"].(string)
	if token == "" || keyID == "" {
		return fmt.Errorf("keys.create returned no token/key id")
	}
	pass(opts.out, "ipc.keys.create", fmt.Sprintf("key_id=%s profile=%v", keyID, keyMap["profile"]))

	httpClient := &http.Client{Timeout: 15 * time.Second}
	// 2026-07-28 stateless tools/list requires Mcp-Method + _meta.
	listRes, statusCode, err := mcpCall(ctx, httpClient, url, token, "tools/list", "", map[string]any{})
	if err != nil {
		return fmt.Errorf("mcp tools/list: %w", err)
	}
	if statusCode != http.StatusOK {
		return fmt.Errorf("mcp tools/list HTTP %d", statusCode)
	}
	tools, _ := listRes["tools"].([]any)
	names := make([]string, 0, len(tools))
	for _, t := range tools {
		if tm, ok := t.(map[string]any); ok {
			if n, ok := tm["name"].(string); ok {
				names = append(names, n)
			}
		}
	}
	if len(names) != 18 {
		return fmt.Errorf("mcp tools/list = %d tools, want 18 core tools: %v", len(names), names)
	}
	required := []string{"session_create", "session_list", "navigate", "snapshot", "click", "fill", "screenshot", "handoff", "resume_request"}
	have := map[string]bool{}
	for _, n := range names {
		have[n] = true
	}
	for _, n := range required {
		if !have[n] {
			return fmt.Errorf("mcp tools/list missing core tool %q", n)
		}
	}
	for _, adv := range []string{"page_evaluate", "cdp_command", "file_upload", "file_download"} {
		if have[adv] {
			return fmt.Errorf("default key must not expose advanced tool %q", adv)
		}
	}
	pass(opts.out, "mcp.tools/list", fmt.Sprintf("%d core tools, 0 advanced (protocol 2026-07-28)", len(names)))

	// tools/call session_list exercises Mcp-Name + structured result without
	// creating a real task space.
	callRes, statusCode, err := mcpCall(ctx, httpClient, url, token, "tools/call", "session_list", map[string]any{
		"name": "session_list", "arguments": map[string]any{},
	})
	if err != nil {
		return fmt.Errorf("mcp tools/call session_list: %w", err)
	}
	if statusCode != http.StatusOK {
		return fmt.Errorf("mcp tools/call session_list HTTP %d", statusCode)
	}
	if isErr, _ := callRes["isError"].(bool); isErr {
		return fmt.Errorf("mcp session_list returned isError: %v", callRes)
	}
	sc, _ := callRes["structuredContent"].(map[string]any)
	if _, ok := sc["sessions"].([]any); !ok {
		return fmt.Errorf("mcp session_list missing sessions array: %v", callRes)
	}
	pass(opts.out, "mcp.tools/call", "session_list structuredContent ok")

	// Bad bearer token must be rejected with 401.
	_, badCode, err := mcpCall(ctx, httpClient, url, "egomcp_"+strings.Repeat("0", 32), "tools/list", "", map[string]any{})
	if err != nil {
		return fmt.Errorf("mcp unauthorized probe: %w", err)
	}
	if badCode != http.StatusUnauthorized {
		return fmt.Errorf("mcp unauthorized probe HTTP %d, want 401", badCode)
	}
	pass(opts.out, "mcp.auth.unauthorized", "bad token -> HTTP 401")

	// Revoke key and verify the old token is rejected with 401/403.
	if _, err := proc.request(ctx, "keys.revoke", map[string]any{"id": keyID}); err != nil {
		return fmt.Errorf("keys.revoke: %w", err)
	}
	_, revokedCode, err := mcpCall(ctx, httpClient, url, token, "tools/list", "", map[string]any{})
	if err != nil {
		return fmt.Errorf("mcp revoked probe: %w", err)
	}
	if revokedCode != http.StatusUnauthorized && revokedCode != http.StatusForbidden {
		return fmt.Errorf("mcp revoked token HTTP %d, want 401/403", revokedCode)
	}
	pass(opts.out, "ipc.keys.revoke", fmt.Sprintf("revoked token -> HTTP %d", revokedCode))

	if _, err := proc.request(ctx, "system.shutdown", map[string]any{}); err != nil {
		return fmt.Errorf("system.shutdown: %w", err)
	}
	cleanupSidecar = false
	if err := proc.waitExit(5 * time.Second); err != nil {
		return err
	}
	pass(opts.out, "sidecar.shutdown", "clean exit")
	fmt.Fprintf(opts.out, "ALL PASS (egosmoke)\n")
	return nil
}

func pass(out io.Writer, step, detail string) {
	fmt.Fprintf(out, "PASS  %s %s\n", step, detail)
}

func exeName(base string) string {
	if runtime.GOOS == "windows" {
		return base + ".exe"
	}
	return base
}

func resolveEgoMCP(explicit string) (string, error) {
	if strings.TrimSpace(explicit) != "" {
		p := explicit
		if info, err := os.Stat(p); err != nil || info.IsDir() {
			return "", fmt.Errorf("egomcp not found at %s", p)
		}
		return p, nil
	}
	if exe, err := os.Executable(); err == nil {
		dir := filepath.Dir(exe)
		for _, cand := range []string{
			filepath.Join(dir, exeName("egomcp")),
			filepath.Join(dir, "..", "Resources", exeName("egomcp")),
		} {
			if info, err := os.Stat(cand); err == nil && !info.IsDir() {
				if abs, err := filepath.Abs(cand); err == nil {
					return abs, nil
				}
				return cand, nil
			}
		}
	}
	if p, err := exec.LookPath(exeName("egomcp")); err == nil {
		return p, nil
	}
	return "", errors.New("egomcp not found next to egosmoke or in PATH; pass -egomcp")
}

func resolveEgoBrowser(explicit, egomcpPath string) (string, error) {
	if strings.TrimSpace(explicit) != "" {
		return explicit, nil
	}
	if env := strings.TrimSpace(os.Getenv("EGOMCP_EGO_BROWSER_PATH")); env != "" {
		return env, nil
	}
	name := exeName("ego-browser")
	var candidates []string
	if exe, err := os.Executable(); err == nil {
		dir := filepath.Dir(exe)
		candidates = append(candidates,
			filepath.Join(dir, name),
			filepath.Join(dir, "..", "Resources", name),
		)
	}
	if egomcpPath != "" {
		dir := filepath.Dir(egomcpPath)
		candidates = append(candidates, filepath.Join(dir, name), filepath.Join(dir, "..", "Resources", name))
	}
	if p, err := exec.LookPath(name); err == nil {
		candidates = append(candidates, p)
	}
	switch runtime.GOOS {
	case "darwin":
		candidates = append(candidates,
			"/Applications/ego-browser.app/Contents/MacOS/ego-browser",
			"/Applications/Ego Lite.app/Contents/MacOS/ego-browser",
			"/Applications/EgoLite.app/Contents/MacOS/ego-browser",
			"/Applications/ego-lite.app/Contents/MacOS/ego-browser",
			"/usr/local/bin/ego-browser",
			"/opt/homebrew/bin/ego-browser",
		)
		if home, err := os.UserHomeDir(); err == nil {
			candidates = append(candidates,
				filepath.Join(home, ".local", "bin", "ego-browser"),
				filepath.Join(home, "bin", "ego-browser"),
			)
		}
	case "windows":
		if local := os.Getenv("LOCALAPPDATA"); local != "" {
			candidates = append(candidates, filepath.Join(local, "Programs", "ego-browser", "ego-browser.exe"))
		}
		if pf := os.Getenv("ProgramFiles"); pf != "" {
			candidates = append(candidates, filepath.Join(pf, "ego-browser", "ego-browser.exe"))
		}
	}
	for _, c := range candidates {
		if info, err := os.Stat(c); err == nil && !info.IsDir() {
			if abs, err := filepath.Abs(c); err == nil {
				return abs, nil
			}
			return c, nil
		}
	}
	return "", errors.New("ego-browser not found; pass -ego-browser PATH or set EGOMCP_EGO_BROWSER_PATH (build/test double: bin/fakeego)")
}

func freePort() (int, error) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	defer ln.Close()
	return ln.Addr().(*net.TCPAddr).Port, nil
}

type syncBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *syncBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *syncBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

type sidecarProc struct {
	cmd      *exec.Cmd
	stdin    io.WriteCloser
	frames   chan map[string]any
	stderr   *syncBuffer
	events   []map[string]any
	nextID   uint64
	verbose  bool
	out      io.Writer
	waitErr  error
	waitOnce sync.Once
	waitDone chan struct{}
}

func startSidecar(ctx context.Context, egomcp, egoBrowser, dataDir, listen string, verbose bool) (*sidecarProc, error) {
	cmd := exec.CommandContext(ctx, egomcp, "--data-dir", dataDir, "--listen", listen, "--ego-browser", egoBrowser)
	if verbose {
		cmd.Stderr = os.Stderr
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	stderr := &syncBuffer{}
	if !verbose {
		cmd.Stderr = stderr
	}
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start %s: %w", egomcp, err)
	}
	p := &sidecarProc{cmd: cmd, stdin: stdin, frames: make(chan map[string]any, 256), stderr: stderr, verbose: verbose, out: io.Discard, waitDone: make(chan struct{})}
	go func() {
		scanner := bufio.NewScanner(stdout)
		scanner.Buffer(make([]byte, 64*1024), 8*1024*1024)
		for scanner.Scan() {
			line := strings.TrimSpace(scanner.Text())
			if line == "" {
				continue
			}
			var m map[string]any
			if err := json.Unmarshal([]byte(line), &m); err != nil {
				continue
			}
			p.frames <- m
		}
		close(p.frames)
	}()
	go func() {
		p.waitErr = cmd.Wait()
		close(p.waitDone)
	}()
	return p, nil
}

func (p *sidecarProc) stderrText() string {
	if p.verbose {
		return "(stderr forwarded)"
	}
	return strings.TrimSpace(p.stderr.String())
}

func isEventFrame(m map[string]any) bool {
	_, hasEvent := m["event"]
	_, hasID := m["id"]
	return hasEvent && !hasID
}

func (p *sidecarProc) waitEvent(ctx context.Context, name string) (map[string]any, error) {
	for _, ev := range p.events {
		if ev["event"] == name {
			return ev, nil
		}
	}
	for {
		select {
		case frame, ok := <-p.frames:
			if !ok {
				return nil, fmt.Errorf("sidecar closed before %s: %s", name, p.stderrText())
			}
			if isEventFrame(frame) {
				p.events = append(p.events, frame)
				if frame["event"] == name {
					return frame, nil
				}
			}
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
}

func (p *sidecarProc) request(ctx context.Context, method string, params map[string]any) (any, error) {
	p.nextID++
	id := p.nextID
	if params == nil {
		params = map[string]any{}
	}
	req := map[string]any{"v": 1, "id": id, "method": method, "params": params}
	line, err := json.Marshal(req)
	if err != nil {
		return nil, err
	}
	if _, err := p.stdin.Write(append(line, '\n')); err != nil {
		return nil, fmt.Errorf("write IPC %s: %w", method, err)
	}
	for {
		select {
		case frame, ok := <-p.frames:
			if !ok {
				return nil, fmt.Errorf("sidecar exited during %s: %s", method, p.stderrText())
			}
			if isEventFrame(frame) {
				p.events = append(p.events, frame)
				continue
			}
			frameID, _ := frame["id"].(float64)
			if uint64(frameID) != id {
				continue
			}
			okBool, _ := frame["ok"].(bool)
			if !okBool {
				errObj, _ := frame["error"].(map[string]any)
				return nil, fmt.Errorf("%s failed: %v: %v", method, errObj["code"], errObj["message"])
			}
			return frame["result"], nil
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
}

func (p *sidecarProc) shutdown(grace time.Duration) {
	_, _ = p.request(context.Background(), "system.shutdown", map[string]any{})
	_ = p.waitExit(grace)
}

func (p *sidecarProc) waitExit(grace time.Duration) error {
	select {
	case <-p.waitDone:
		if p.waitErr != nil {
			return fmt.Errorf("sidecar exit: %w", p.waitErr)
		}
		return nil
	case <-time.After(grace):
		_ = p.cmd.Process.Kill()
		<-p.waitDone
		return fmt.Errorf("sidecar did not exit within %s", grace)
	}
}

func mcpCall(ctx context.Context, client *http.Client, url, token, method, toolName string, params map[string]any) (map[string]any, int, error) {
	p := map[string]any{}
	for k, v := range params {
		p[k] = v
	}
	meta, _ := p["_meta"].(map[string]any)
	if meta == nil {
		meta = map[string]any{}
	}
	meta["io.modelcontextprotocol/protocolVersion"] = "2026-07-28"
	if _, ok := meta["io.modelcontextprotocol/clientCapabilities"]; !ok {
		meta["io.modelcontextprotocol/clientCapabilities"] = map[string]any{}
	}
	p["_meta"] = meta
	body, err := json.Marshal(map[string]any{
		"jsonrpc": "2.0", "id": 1, "method": method, "params": p,
	})
	if err != nil {
		return nil, 0, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, url, bytes.NewReader(body))
	if err != nil {
		return nil, 0, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json, text/event-stream")
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("MCP-Protocol-Version", "2026-07-28")
	req.Header.Set("Mcp-Method", method)
	if toolName != "" {
		req.Header.Set("Mcp-Name", toolName)
	}
	resp, err := client.Do(req)
	if err != nil {
		return nil, 0, err
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, resp.StatusCode, err
	}
	if resp.StatusCode != http.StatusOK {
		return nil, resp.StatusCode, nil
	}
	frame, err := parseMCPResponse(raw, resp.Header.Get("Content-Type"))
	if err != nil {
		return nil, resp.StatusCode, err
	}
	if rpcErr, ok := frame["error"].(map[string]any); ok {
		return nil, resp.StatusCode, fmt.Errorf("JSON-RPC error: %v", rpcErr)
	}
	result, _ := frame["result"].(map[string]any)
	if result == nil {
		return nil, resp.StatusCode, fmt.Errorf("MCP response missing result: %s", raw)
	}
	return result, resp.StatusCode, nil
}

func parseMCPResponse(raw []byte, contentType string) (map[string]any, error) {
	if strings.Contains(strings.ToLower(contentType), "text/event-stream") {
		for _, line := range strings.Split(string(raw), "\n") {
			line = strings.TrimSpace(line)
			if !strings.HasPrefix(line, "data:") {
				continue
			}
			payload := strings.TrimSpace(strings.TrimPrefix(line, "data:"))
			if payload == "" {
				continue
			}
			var m map[string]any
			if json.Unmarshal([]byte(payload), &m) == nil {
				if _, ok := m["result"]; ok {
					return m, nil
				}
				if _, ok := m["error"]; ok {
					return m, nil
				}
			}
		}
		return nil, errors.New("no JSON-RPC frame in SSE response")
	}
	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil {
		return nil, fmt.Errorf("invalid MCP response JSON: %w", err)
	}
	return m, nil
}
