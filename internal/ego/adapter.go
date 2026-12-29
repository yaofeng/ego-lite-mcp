package ego

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"time"
)

// OpResult is the outcome of one adapter operation.
type OpResult struct {
	Data          json.RawMessage
	Ownership     string
	PauseDetected bool
	ExitCode      int
	DurationMs    int64
	Stderr        string
}

// HandedOff reports whether the runtime says control is with the user (pause
// text even with exit code 0, or ownership agentDelegatedToUser/user).
func (r OpResult) HandedOff() bool {
	if r.PauseDetected {
		return true
	}
	return IsUserOwnership(r.Ownership)
}

// IsUserOwnership reports whether ownership means the user currently controls
// the task space.
func IsUserOwnership(ownership string) bool {
	o := strings.ToLower(strings.TrimSpace(ownership))
	return o == "agentdelegatedtouser" || o == "user"
}

// Adapter maps high-level ops to RenderScript + Runner + ParseResult.
type Adapter struct {
	Runner Runner
}

// NewAdapter wraps a Runner.
func NewAdapter(runner Runner) *Adapter {
	return &Adapter{Runner: runner}
}

// RunOp executes op with args through the runner.
func (a *Adapter) RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration, env []string) (OpResult, *OpError) {
	if a == nil || a.Runner == nil {
		return OpResult{}, &OpError{Code: "upstream_unavailable", Message: "ego runner is not configured"}
	}
	script, marker := RenderScript(op, args)
	res, err := a.Runner.Run(ctx, script, RunOptions{
		Marker:  marker,
		Timeout: timeout,
		Env:     env,
		Label:   op,
	})
	if err != nil {
		return OpResult{}, &OpError{Code: "upstream_unavailable", Message: "ego-browser failed to start: " + sanitizeOpMessage(err.Error())}
	}
	out := OpResult{ExitCode: res.ExitCode, DurationMs: res.DurationMs, Stderr: string(res.Stderr)}
	if res.Canceled {
		return out, &OpError{Code: "canceled", Message: "ego-browser call was canceled"}
	}
	if res.TimedOut {
		return out, &OpError{Code: "upstream_timeout", Message: "ego-browser call timed out"}
	}
	parsed, perr := ParseOutput(res.Stdout, res.Stderr, marker)
	if perr != nil {
		if res.PauseDetected || parsed.PauseDetected {
			out.PauseDetected = true
			return out, nil
		}
		if res.ExitCode != 0 {
			return out, &OpError{Code: "upstream_error", Message: fmt.Sprintf("ego-browser exited with code %d: %s", res.ExitCode, sanitizeOpMessage(outputTail(res.Stdout, res.Stderr, 3)))}
		}
		if oe, ok := perr.(*OpError); ok {
			return out, oe
		}
		return out, &OpError{Code: "upstream_protocol_error", Message: sanitizeOpMessage(perr.Error())}
	}
	if parsed.PauseDetected {
		out.PauseDetected = true
		return out, nil
	}
	out.Data = parsed.Data
	out.Ownership = parsed.Ownership
	if out.Ownership == "" && len(parsed.Data) > 0 {
		var dataObj struct {
			Ownership string `json:"ownership"`
		}
		if json.Unmarshal(parsed.Data, &dataObj) == nil {
			out.Ownership = dataObj.Ownership
		}
	}
	if parsed.Error != nil {
		code := parsed.Error.Code
		if code == "" {
			code = "upstream_error"
		}
		return out, &OpError{Code: code, Message: sanitizeOpMessage(parsed.Error.Message)}
	}
	if res.ExitCode != 0 {
		return out, &OpError{Code: "upstream_error", Message: fmt.Sprintf("ego-browser exited with code %d", res.ExitCode)}
	}
	if !parsed.OK {
		return out, &OpError{Code: "upstream_error", Message: "runtime reported ok=false without an error"}
	}
	return out, nil
}

// TakeOverTaskSpace invokes the official takeover API. Business code must call
// this only from session.DecideApproval(approve=true).
func (a *Adapter) TakeOverTaskSpace(ctx context.Context, spaceName string, timeout time.Duration) (OpResult, *OpError) {
	return a.RunOp(ctx, "takeover", map[string]any{"space_name": spaceName}, timeout, nil)
}

func sanitizeOpMessage(s string) string {
	// Never leak full API tokens into tool errors.
	for {
		idx := strings.Index(s, "egomcp_")
		if idx < 0 {
			break
		}
		end := idx + len("egomcp_")
		for end < len(s) && (isTokenChar(s[end])) {
			end++
		}
		s = s[:idx] + "egomcp_<redacted>" + s[end:]
	}
	if len(s) > 1024 {
		s = s[:1024]
	}
	return s
}

func isTokenChar(c byte) bool {
	return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_' || c == '-'
}

func lastLines(s string, n int) string {
	lines := strings.Split(strings.TrimSpace(s), "\n")
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return strings.Join(lines, " | ")
}

// outputTail summarizes the last lines of both streams for exit-code errors.
// ego-browser 0.6.6 moved script output (and some failures) to stdout, so
// looking only at stderr can hide the actual diagnostic.
func outputTail(stdout, stderr []byte, n int) string {
	parts := make([]string, 0, 2)
	if s := lastLines(string(stderr), n); s != "" {
		parts = append(parts, "stderr: "+s)
	}
	if s := lastLines(string(stdout), n); s != "" {
		parts = append(parts, "stdout: "+s)
	}
	return strings.Join(parts, " | ")
}
