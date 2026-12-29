// Command fakeego is a deterministic test double for the official
// `ego-browser` CLI used by adapter tests and the M0/S1 lifecycle spike.
//
// It reads a generated script from stdin, extracts the
// `const __EGOMCP_OP`, `const __EGOMCP_ARGS` and `const __EGOMCP_MARKER`
// lines, and by default emits all output on stderr to mirror the 0.6.5 real
// runtime (`ego-browser nodejs` wrote script output and its trailing status
// line to stderr and left stdout empty). The `stdout_result` and
// `pause_stdout` scenarios mirror ego-browser 0.6.6, where script console.log
// output goes to stdout while the CLI's own notices stay on stderr.
//
// Behaviour is selected with environment variables:
//
//	FAKEEGO_SCENARIO   ok | exit1 | pause | result_error | stdout_result | pause_stdout | hang | delayed_write | lingering_child | node_reuse | ownership_user (default ok)
//	FAKEEGO_EXIT_CODE  override the process exit code
//	FAKEEGO_LOG        append one JSON line per invocation to this file
//	FAKEEGO_HANG_MS    hang duration (default 60000)
//	FAKEEGO_GRANDCHILD_PIDFILE  write the spawned grandchild PID here ("hang")
//	FAKEEGO_READY_FILE          write "<self-pid> <grandchild-pid>" once "hang" is ready
//	FAKEEGO_STARTUP_DELAY_MS    delay before any output (simulate slow cold start)
//
// The two M0 acceptance scenarios are documented in delayed_write.go and
// node_reuse.go:
//
//	delayed_write  starts a detached writer that outlives the CLI process and
//	               writes FAKEEGO_DELAYED_WRITE_PATH after FAKEEGO_DELAY_MS
//	               (model: a download finalized by the browser after the CLI
//	               exited; delivery must be gated on success + authorization).
//	node_reuse     reuses node ids across separate CLI calls and requires
//	               selectors to be resolved inside the same call with domains
//	               enabled on demand (model: DOM/CSS/Performance node queries).
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"
)

const (
	defaultMarker = "@@EGOMCP@@"
	// PauseText is the first line of the hard-stop message emitted by the
	// official runtime while control is delegated to the user.
	PauseText = "Control of this task space is with the user, either through task.handOff() or a takeover in the browser, so browser commands are paused."
	fullPause = PauseText + "\n" +
		"This is a hard stop, not an obstacle to route around — do not retry and do not take control back on your own.\n" +
		"Wait until the user explicitly asks you to continue, then take control back and resume:\n" +
		"  const task = await takeOverTaskSpace(name)\n"
)

type script struct {
	Op     string
	Args   json.RawMessage
	Marker string
}

func parseScript(src string) (script, error) {
	out := script{Args: json.RawMessage(`{}`), Marker: defaultMarker}
	sawOp := false
	for _, rawLine := range strings.Split(src, "\n") {
		line := strings.TrimSpace(rawLine)
		switch {
		case strings.HasPrefix(line, "const __EGOMCP_OP"):
			value, err := stringInitializer(line, "const __EGOMCP_OP")
			if err != nil {
				return out, fmt.Errorf("parse __EGOMCP_OP: %w", err)
			}
			out.Op = value
			sawOp = true
		case strings.HasPrefix(line, "const __EGOMCP_ARGS"):
			value, err := rawInitializer(line, "const __EGOMCP_ARGS")
			if err != nil {
				return out, fmt.Errorf("parse __EGOMCP_ARGS: %w", err)
			}
			if !json.Valid([]byte(value)) {
				return out, fmt.Errorf("__EGOMCP_ARGS is not valid JSON: %q", value)
			}
			out.Args = json.RawMessage(value)
		case strings.HasPrefix(line, "const __EGOMCP_MARKER"):
			value, err := stringInitializer(line, "const __EGOMCP_MARKER")
			if err != nil {
				return out, fmt.Errorf("parse __EGOMCP_MARKER: %w", err)
			}
			if value != "" {
				out.Marker = value
			}
		}
	}
	if !sawOp {
		return out, errors.New("missing const __EGOMCP_OP line in script")
	}
	return out, nil
}

func initializerRHS(line, prefix string) (string, error) {
	rest := strings.TrimPrefix(line, prefix)
	rest = strings.TrimSpace(rest)
	if !strings.HasPrefix(rest, "=") {
		return "", fmt.Errorf("expected '=' after %s", prefix)
	}
	rest = strings.TrimSpace(strings.TrimPrefix(rest, "="))
	rest = strings.TrimSuffix(rest, ";")
	return strings.TrimSpace(rest), nil
}

func stringInitializer(line, prefix string) (string, error) {
	rhs, err := initializerRHS(line, prefix)
	if err != nil {
		return "", err
	}
	var s string
	if err := json.Unmarshal([]byte(rhs), &s); err != nil {
		return "", fmt.Errorf("expected JSON string literal, got %q: %w", rhs, err)
	}
	return s, nil
}

func rawInitializer(line, prefix string) (string, error) {
	return initializerRHS(line, prefix)
}

type resultEnvelope struct {
	OK        bool            `json:"ok"`
	Op        string          `json:"op"`
	Args      json.RawMessage `json:"args,omitempty"`
	Data      json.RawMessage `json:"data,omitempty"`
	Ownership string          `json:"ownership,omitempty"`
	Error     *resultError    `json:"error,omitempty"`
}

type resultError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func appendLog(sc script, scenario string, scriptLen int) {
	logPath := os.Getenv("FAKEEGO_LOG")
	if logPath == "" {
		return
	}
	entry := struct {
		TS          string          `json:"ts"`
		PID         int             `json:"pid"`
		Op          string          `json:"op"`
		Args        json.RawMessage `json:"args"`
		Scenario    string          `json:"scenario"`
		ScriptBytes int             `json:"script_bytes"`
	}{
		TS:          time.Now().UTC().Format(time.RFC3339Nano),
		PID:         os.Getpid(),
		Op:          sc.Op,
		Args:        sc.Args,
		Scenario:    scenario,
		ScriptBytes: scriptLen,
	}
	data, err := json.Marshal(entry)
	if err != nil {
		return
	}
	f, err := os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return
	}
	defer f.Close()
	_, _ = f.Write(append(data, '\n'))
}

func envInt(name string, fallback int) int {
	v := strings.TrimSpace(os.Getenv(name))
	if v == "" {
		return fallback
	}
	n, err := strconv.Atoi(v)
	if err != nil {
		return fallback
	}
	return n
}

func grandchildCommand() *exec.Cmd {
	if custom := strings.TrimSpace(os.Getenv("FAKEEGO_GRANDCHILD_CMD")); custom != "" {
		if runtime.GOOS == "windows" {
			return exec.Command("cmd", "/c", custom)
		}
		return exec.Command("sh", "-c", custom)
	}
	if runtime.GOOS == "windows" {
		return exec.Command("cmd", "/c", "ping -n 120 127.0.0.1 > nul")
	}
	return exec.Command("sleep", "600")
}

// writeReadyFile marks the point where the hang scenario has finished its
// cold start (pid line printed, grandchild spawned, pid-file written). Tests
// wait for this file before starting the operation timer (timeout/cancel), so
// process cold start is not conflated with the latency under test.
func writeReadyFile(grandchildPID int) {
	readyPath := strings.TrimSpace(os.Getenv("FAKEEGO_READY_FILE"))
	if readyPath == "" {
		return
	}
	_ = os.WriteFile(readyPath, []byte(fmt.Sprintf("%d %d\n", os.Getpid(), grandchildPID)), 0o600)
}

// extractFakeData returns args["__fake_data"] when present so tests can
// simulate structured runtime data without changing the generic ok envelope
// (existing flows omit it and keep the exact legacy result shape).
func extractFakeData(args json.RawMessage) json.RawMessage {
	var m map[string]json.RawMessage
	if err := json.Unmarshal(args, &m); err != nil {
		return nil
	}
	if d, ok := m["__fake_data"]; ok {
		return d
	}
	return nil
}

type fakeCreatedProfile struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

func loadCreatedProfiles() []fakeCreatedProfile {
	path := strings.TrimSpace(os.Getenv("FAKEGO_PROFILES_STATE"))
	if path == "" {
		return nil
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return nil
	}
	var list []fakeCreatedProfile
	if err := json.Unmarshal(data, &list); err != nil {
		return nil
	}
	return list
}

func saveCreatedProfiles(list []fakeCreatedProfile) {
	path := strings.TrimSpace(os.Getenv("FAKEGO_PROFILES_STATE"))
	if path == "" {
		return
	}
	data, err := json.Marshal(list)
	if err != nil {
		return
	}
	_ = os.MkdirAll(filepath.Dir(path), 0o700)
	_ = os.WriteFile(path, data, 0o600)
}

func appendCreatedProfile(profile fakeCreatedProfile) {
	list := loadCreatedProfiles()
	for i := range list {
		if list[i].ID == profile.ID {
			list[i] = profile
			saveCreatedProfiles(list)
			return
		}
	}
	list = append(list, profile)
	saveCreatedProfiles(list)
}

// fakeCreateProfile emulates ego.createProfile(name) returning {id,name} and
// persists created profiles for subsequent lists in FAKEGO_PROFILES_STATE.
func fakeCreateProfile(rawArgs json.RawMessage) (json.RawMessage, *resultError) {
	var args struct {
		Name string `json:"name"`
	}
	_ = json.Unmarshal(rawArgs, &args)
	name := strings.TrimSpace(args.Name)
	if name == "" {
		return nil, &resultError{Code: "invalid_params", Message: "profile name is required"}
	}
	id := strings.TrimSpace(os.Getenv("FAKEGO_PROFILE_CREATED_ID"))
	if id == "" {
		id = name
	}
	appendCreatedProfile(fakeCreatedProfile{ID: id, Name: name})
	b, _ := json.Marshal(map[string]any{"id": id, "name": name})
	return b, nil
}

// fakeProfilesData returns the runtime profile list; FAKEGO_PROFILES
// (comma-separated names) or FAKEGO_PROFILES_JSON can override it for tests.
// Profiles created through profile_create are merged from FAKEGO_PROFILES_STATE.
func fakeProfilesData() json.RawMessage {
	var profiles []map[string]any
	if raw := strings.TrimSpace(os.Getenv("FAKEGO_PROFILES_JSON")); raw != "" && json.Valid([]byte(raw)) {
		var wrapped struct {
			Profiles []map[string]any `json:"profiles"`
		}
		if err := json.Unmarshal([]byte(raw), &wrapped); err == nil && wrapped.Profiles != nil {
			profiles = wrapped.Profiles
		} else {
			var arr []map[string]any
			if err := json.Unmarshal([]byte(raw), &arr); err == nil && arr != nil {
				profiles = arr
			}
		}
		if profiles == nil {
			return json.RawMessage(raw)
		}
	} else {
		names := []string{"Default"}
		if override := strings.TrimSpace(os.Getenv("FAKEGO_PROFILES")); override != "" {
			names = nil
			for _, n := range strings.Split(override, ",") {
				if n = strings.TrimSpace(n); n != "" {
					names = append(names, n)
				}
			}
		}
		profiles = make([]map[string]any, 0, len(names))
		for i, n := range names {
			profiles = append(profiles, map[string]any{"id": n, "name": n, "isDefault": i == 0})
		}
	}
	seen := make(map[string]bool, len(profiles))
	for _, p := range profiles {
		if id, ok := p["id"].(string); ok {
			seen[id] = true
		}
	}
	for _, created := range loadCreatedProfiles() {
		if created.ID == "" || seen[created.ID] {
			continue
		}
		profiles = append(profiles, map[string]any{"id": created.ID, "name": created.Name, "isDefault": false})
		seen[created.ID] = true
	}
	b, _ := json.Marshal(map[string]any{"profiles": profiles})
	return b
}

// fakeHandleDownload emulates a runtime download: write the payload into the
// adapter-provided save_to staging path and return the suggested filename.
func fakeHandleDownload(rawArgs json.RawMessage) json.RawMessage {
	var args struct {
		SaveTo string `json:"save_to"`
	}
	_ = json.Unmarshal(rawArgs, &args)
	if args.SaveTo == "" {
		return nil
	}
	content := os.Getenv("FAKEGO_DOWNLOAD_CONTENT")
	if content == "" {
		content = "egomcp-fake-download\n"
	}
	if err := os.MkdirAll(filepath.Dir(args.SaveTo), 0o700); err != nil {
		return nil
	}
	if err := os.WriteFile(args.SaveTo, []byte(content), 0o600); err != nil {
		return nil
	}
	name := strings.TrimSpace(os.Getenv("FAKEGO_DOWNLOAD_NAME"))
	if name == "" {
		name = "fake-download.txt"
	}
	b, _ := json.Marshal(map[string]any{"suggested_name": name})
	return b
}

func emitResultTo(w io.Writer, marker string, env resultEnvelope) {
	data, err := json.Marshal(env)
	if err != nil {
		fmt.Fprintf(os.Stderr, "Error: fakeego marshal result: %v\n", err)
		return
	}
	fmt.Fprintf(w, "%s%s\n", marker, data)
}

func emitResult(marker string, env resultEnvelope) {
	emitResultTo(os.Stderr, marker, env)
}

func fakeegoVersion() string {
	if v := strings.TrimSpace(os.Getenv("FAKEEGO_VERSION")); v != "" {
		return v
	}
	return "0.6.5.30"
}

func fakeegoSkillOutput() string {
	if v := strings.TrimSpace(os.Getenv("FAKEEGO_SKILL_VERSION")); v != "" {
		return v + " (macos)"
	}
	return "v2.3.1 (macos)"
}

func main() {
	if len(os.Args) > 1 {
		switch os.Args[1] {
		case "--version":
			fmt.Fprintln(os.Stderr, "ego-browser "+fakeegoVersion())
			return
		case "skill":
			fmt.Fprintln(os.Stderr, fakeegoSkillOutput())
			return
		}
	}
	if os.Getenv(internalWriterEnv) == "1" {
		runDelayedWriter()
		return
	}
	if os.Getenv(internalLingerEnv) == "1" {
		runLingeringChild()
		return
	}
	scriptBytes, err := io.ReadAll(os.Stdin)
	if err != nil {
		fmt.Fprintf(os.Stderr, "Error: fakeego read stdin: %v\n", err)
		os.Exit(2)
	}
	sc, err := parseScript(string(scriptBytes))
	if err != nil {
		fmt.Fprintf(os.Stderr, "fakeego: %v\n", err)
		os.Exit(2)
	}
	scenario := strings.TrimSpace(os.Getenv("FAKEEGO_SCENARIO"))
	if scenario == "" {
		scenario = "ok"
	}
	// Test hook: simulate a slow CLI cold start before any output is emitted.
	if delay := envInt("FAKEEGO_STARTUP_DELAY_MS", 0); delay > 0 {
		time.Sleep(time.Duration(delay) * time.Millisecond)
	}

	appendLog(sc, scenario, len(scriptBytes))
	fmt.Fprintf(os.Stderr, "[fakeego] pid=%d\n", os.Getpid())
	fmt.Fprintln(os.Stderr, "[ego-browser:notice] fakeego test double 0.0.0 (update available: fakeego 0.0.1)")

	exitCode := 0
	switch scenario {
	case "ok":
		data := extractFakeData(sc.Args)
		if data == nil && sc.Op == "ownership" {
			data = json.RawMessage(`{"ownership":"agent"}`)
		}
		if data == nil && sc.Op == "profiles" {
			data = fakeProfilesData()
		}
		if data == nil && sc.Op == "profile_create" {
			if strings.TrimSpace(os.Getenv("FAKEGO_PROFILE_CREATE_UNSUPPORTED")) == "1" {
				emitResult(sc.Marker, resultEnvelope{
					OK: false, Op: sc.Op, Args: sc.Args,
					Error: &resultError{Code: "profile_create_unsupported", Message: "createProfile is not supported by this ego-lite runtime"},
				})
				break
			}
			created, rerr := fakeCreateProfile(sc.Args)
			if rerr != nil {
				emitResult(sc.Marker, resultEnvelope{OK: false, Op: sc.Op, Args: sc.Args, Error: rerr})
				break
			}
			data = created
		}
		if data == nil && sc.Op == "screenshot" {
			data = json.RawMessage(`{"data_base64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="}`)
		}
		if data == nil && sc.Op == "download" {
			data = fakeHandleDownload(sc.Args)
		}
		emitResult(sc.Marker, resultEnvelope{OK: true, Op: sc.Op, Args: sc.Args, Data: data})
	case "ownership_user":
		emitResult(sc.Marker, resultEnvelope{OK: true, Op: sc.Op, Args: sc.Args, Ownership: "agentDelegatedToUser"})
	case "stdout_result":
		// ego-browser 0.6.6 routes script console.log to stdout. Keep a CLI
		// notice on stderr so tests prove stderr noise does not hide it.
		fmt.Fprintln(os.Stderr, "[ego-browser:notice] fakeego 0.6.6 stream layout")
		emitResultTo(os.Stdout, sc.Marker, resultEnvelope{OK: true, Op: sc.Op, Args: sc.Args, Data: extractFakeData(sc.Args)})
	case "exit1":
		fmt.Fprintf(os.Stderr, "Error: fakeego simulated failure for op %q\n", sc.Op)
		exitCode = 1
	case "result_error":
		emitResult(sc.Marker, resultEnvelope{
			OK: false,
			Op: sc.Op,
			Error: &resultError{
				Code:    "fake_error",
				Message: "simulated failure",
			},
		})
	case "delayed_write":
		exitCode = scenarioDelayedWrite(sc)
	case "lingering_child":
		exitCode = scenarioLingeringChild(sc)
	case "node_reuse":
		exitCode = scenarioNodeReuse(sc)
	case "pause":
		fmt.Fprint(os.Stderr, fullPause)
	case "pause_stdout":
		fmt.Fprint(os.Stdout, fullPause)
	case "hang":
		child := grandchildCommand()
		if err := child.Start(); err != nil {
			fmt.Fprintf(os.Stderr, "Error: fakeego start grandchild: %v\n", err)
			exitCode = 1
			break
		}
		if pidFile := strings.TrimSpace(os.Getenv("FAKEEGO_GRANDCHILD_PIDFILE")); pidFile != "" {
			_ = os.WriteFile(pidFile, []byte(strconv.Itoa(child.Process.Pid)+"\n"), 0o600)
		}
		fmt.Fprintf(os.Stderr, "[fakeego] grandchild pid=%d\n", child.Process.Pid)
		writeReadyFile(child.Process.Pid)
		time.Sleep(time.Duration(envInt("FAKEEGO_HANG_MS", 60000)) * time.Millisecond)
		emitResult(sc.Marker, resultEnvelope{OK: true, Op: sc.Op, Args: sc.Args})
	default:
		fmt.Fprintf(os.Stderr, "fakeego: unknown scenario %q\n", scenario)
		exitCode = 2
	}

	if override := strings.TrimSpace(os.Getenv("FAKEEGO_EXIT_CODE")); override != "" {
		if n, err := strconv.Atoi(override); err == nil {
			exitCode = n
		}
	}
	os.Exit(exitCode)
}
