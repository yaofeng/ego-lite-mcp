// Package ipc defines the NDJSON control protocol spoken between the desktop
// GUI (parent) and the Go sidecar (child) over stdin/stdout. Protocol v=1:
//
//	request  {"v":1,"id":<u64>,"method":"...","params":{...}}
//	response {"v":1,"id":<u64>,"ok":true,"result":{...}}
//	response {"v":1,"id":<u64>,"ok":false,"error":{"code":"...","message":"..."}}
//	event    {"v":1,"event":"...","seq":<u64>,"data":{...}}
//
// Every line is a single compact JSON object terminated by '\n'. Human
// readable logs go to stderr and never share stdout with protocol frames.
package ipc

import (
	"bytes"
	"encoding/json"
	"fmt"
)

// Version is the IPC envelope version.
const Version = 1

// Error is a structured IPC error. Field optionally names the form field a
// validation error applies to (e.g. "listen_port").
type Error struct {
	Code    string `json:"code"`
	Message string `json:"message"`
	Field   string `json:"field,omitempty"`
}

func (e *Error) Error() string {
	if e == nil {
		return ""
	}
	return fmt.Sprintf("%s: %s", e.Code, e.Message)
}

// Request is a parent-to-sidecar call.
type Request struct {
	V      int             `json:"v"`
	ID     uint64          `json:"id"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params,omitempty"`
}

// Response is the reply to a Request.
type Response struct {
	V      int    `json:"v"`
	ID     uint64 `json:"id"`
	OK     bool   `json:"ok"`
	Result any    `json:"result,omitempty"`
	Error  *Error `json:"error,omitempty"`
}

// Event is a sidecar-initiated notification.
type Event struct {
	V     int    `json:"v"`
	Event string `json:"event"`
	Seq   uint64 `json:"seq"`
	Data  any    `json:"data,omitempty"`
}

// NewOKResponse builds a successful response.
func NewOKResponse(id uint64, result any) Response {
	if result == nil {
		result = struct{}{}
	}
	return Response{V: Version, ID: id, OK: true, Result: result}
}

// NewErrorResponse builds a failed response.
func NewErrorResponse(id uint64, code, message string) Response {
	return Response{V: Version, ID: id, OK: false, Error: &Error{Code: code, Message: message}}
}

// NewEvent builds a sidecar event.
func NewEvent(seq uint64, name string, data any) Event {
	return Event{V: Version, Event: name, Seq: seq, Data: data}
}

// DecodeRequest parses and validates one request line. A returned *Error uses
// stable codes so the GUI can surface protocol mistakes.
func DecodeRequest(line []byte) (Request, *Error) {
	// PowerShell 5.1's Process.StandardInput StreamWriter emits a UTF-8 BOM
	// before the first frame it writes. Accept it like any other JSON client.
	line = bytes.TrimPrefix(line, []byte{0xEF, 0xBB, 0xBF})
	var wire struct {
		V      *int            `json:"v"`
		ID     *uint64         `json:"id"`
		Method string          `json:"method"`
		Params json.RawMessage `json:"params"`
	}
	if err := json.Unmarshal(bytes.TrimSpace(line), &wire); err != nil {
		return Request{}, &Error{Code: "invalid_json", Message: "request is not valid JSON"}
	}
	if wire.V == nil || *wire.V != Version {
		return Request{}, &Error{Code: "unsupported_ipc_version", Message: "unsupported ipc envelope version"}
	}
	if wire.ID == nil {
		return Request{}, &Error{Code: "invalid_request", Message: "missing request id"}
	}
	if wire.Method == "" {
		return Request{}, &Error{Code: "invalid_request", Message: "missing method"}
	}
	return Request{V: *wire.V, ID: *wire.ID, Method: wire.Method, Params: wire.Params}, nil
}

// EncodeLine serialises v as one compact JSON line terminated by '\n'.
func EncodeLine(v any) ([]byte, error) {
	data, err := json.Marshal(v)
	if err != nil {
		return nil, err
	}
	return append(data, '\n'), nil
}
