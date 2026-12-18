package ego

import (
	"bytes"
	"encoding/json"
	"strings"
)

// StructuredError is an error reported by the runtime inside the result
// envelope.
type StructuredError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *StructuredError) Error() string {
	if e == nil {
		return ""
	}
	return e.Code + ": " + e.Message
}

// OpError is an adapter-level error with a stable code.
type OpError struct {
	Code    string
	Message string
}

func (e *OpError) Error() string { return e.Code + ": " + e.Message }

// ParsedResult is the parsed marker envelope from stderr.
type ParsedResult struct {
	OK            bool
	Data          json.RawMessage
	Error         *StructuredError
	Ownership     string
	PauseDetected bool
}

// ParseResult scans stderr for this call's unique marker line. Lines with
// other markers and notice lines are ignored. With no marker line, the pause
// text yields PauseDetected (the runtime exits 0 while control is with the
// user); anything else is upstream_protocol_error.
func ParseResult(stderr []byte, marker string) (ParsedResult, error) {
	if marker == "" {
		return ParsedResult{}, &OpError{Code: "upstream_protocol_error", Message: "empty result marker"}
	}
	for _, rawLine := range bytes.Split(stderr, []byte("\n")) {
		line := strings.TrimSuffix(string(rawLine), "\r")
		if !strings.HasPrefix(line, marker) {
			continue
		}
		payload := strings.TrimSpace(line[len(marker):])
		var env struct {
			OK        *bool            `json:"ok"`
			Data      json.RawMessage  `json:"data"`
			Error     *StructuredError `json:"error"`
			Ownership string           `json:"ownership"`
		}
		if err := json.Unmarshal([]byte(payload), &env); err != nil || env.OK == nil {
			return ParsedResult{}, &OpError{Code: "upstream_protocol_error", Message: "result marker carried invalid JSON"}
		}
		return ParsedResult{OK: *env.OK, Data: env.Data, Error: env.Error, Ownership: env.Ownership}, nil
	}
	if bytes.Contains(stderr, []byte(PauseText)) {
		return ParsedResult{PauseDetected: true}, nil
	}
	return ParsedResult{}, &OpError{Code: "upstream_protocol_error", Message: "result marker not found in stderr"}
}
