package ipc

import (
	"bytes"
	"context"
	"encoding/json"
	"strings"
	"sync"
	"testing"
)

func TestRequestDecodeValid(t *testing.T) {
	line := `{"v":1,"id":42,"method":"system.status","params":{"verbose":true}}`
	req, apiErr := DecodeRequest([]byte(line))
	if apiErr != nil {
		t.Fatalf("DecodeRequest: %v", apiErr)
	}
	if req.V != 1 || req.ID != 42 || req.Method != "system.status" {
		t.Errorf("unexpected request: %+v", req)
	}
	var params struct {
		Verbose bool `json:"verbose"`
	}
	if err := json.Unmarshal(req.Params, &params); err != nil || !params.Verbose {
		t.Errorf("params not preserved: %s (%v)", req.Params, err)
	}
}

func TestDecodeRequestRejectsInvalidEnvelopes(t *testing.T) {
	cases := []struct {
		name string
		line string
		code string
	}{
		{"malformed_json", `{"v":1,`, "invalid_json"},
		{"wrong_version", `{"v":2,"id":1,"method":"system.status"}`, "unsupported_ipc_version"},
		{"missing_method", `{"v":1,"id":1,"method":""}`, "invalid_request"},
		{"missing_id", `{"v":1,"method":"system.status"}`, "invalid_request"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, apiErr := DecodeRequest([]byte(tc.line))
			if apiErr == nil {
				t.Fatalf("DecodeRequest(%s) = nil error, want %s", tc.line, tc.code)
			}
			if apiErr.Code != tc.code {
				t.Errorf("code = %q, want %q", apiErr.Code, tc.code)
			}
		})
	}
}

func TestResponseShapes(t *testing.T) {
	okLine, err := EncodeLine(NewOKResponse(7, map[string]any{"pid": 123}))
	if err != nil {
		t.Fatalf("EncodeLine ok: %v", err)
	}
	if !strings.HasSuffix(string(okLine), "\n") {
		t.Fatalf("EncodeLine must end with newline: %q", okLine)
	}
	var raw map[string]any
	if err := json.Unmarshal(okLine, &raw); err != nil {
		t.Fatalf("unmarshal ok line: %v", err)
	}
	if raw["ok"] != true || raw["id"] != float64(7) || raw["v"] != float64(1) {
		t.Errorf("unexpected ok response: %s", okLine)
	}
	if _, has := raw["error"]; has {
		t.Errorf("ok response must not contain error: %s", okLine)
	}

	errLine, err := EncodeLine(NewErrorResponse(8, "boom", "something failed"))
	if err != nil {
		t.Fatalf("EncodeLine err: %v", err)
	}
	var rawErr map[string]any
	if err := json.Unmarshal(errLine, &rawErr); err != nil {
		t.Fatalf("unmarshal err line: %v", err)
	}
	if rawErr["ok"] != false {
		t.Errorf("error response ok = %v, want false", rawErr["ok"])
	}
	errObj, ok := rawErr["error"].(map[string]any)
	if !ok || errObj["code"] != "boom" || errObj["message"] != "something failed" {
		t.Errorf("unexpected error object: %s", errLine)
	}
	if _, has := rawErr["result"]; has {
		t.Errorf("error response must not contain result: %s", errLine)
	}
}

func TestEventShape(t *testing.T) {
	line, err := EncodeLine(NewEvent(3, "service.started", map[string]any{"version": "0.1.0"}))
	if err != nil {
		t.Fatalf("EncodeLine event: %v", err)
	}
	var ev Event
	if err := json.Unmarshal(line, &ev); err != nil {
		t.Fatalf("unmarshal event: %v", err)
	}
	if ev.V != 1 || ev.Event != "service.started" || ev.Seq != 3 {
		t.Errorf("unexpected event: %+v", ev)
	}
}

func TestServerEmitConcurrentOrdered(t *testing.T) {
	var buf bytes.Buffer
	srv := NewServer(func(ctx context.Context, method string, params json.RawMessage) (any, *Error) {
		return map[string]any{}, nil
	}, &buf)
	const n = 200
	var wg sync.WaitGroup
	wg.Add(n)
	for i := 0; i < n; i++ {
		go func() {
			defer wg.Done()
			srv.Emit("tick", map[string]any{"ok": true})
		}()
	}
	wg.Wait()
	lines := strings.Split(strings.TrimSpace(buf.String()), "\n")
	if len(lines) != n {
		t.Fatalf("emitted lines = %d, want %d", len(lines), n)
	}
	last := uint64(0)
	for i, line := range lines {
		var ev Event
		if err := json.Unmarshal([]byte(line), &ev); err != nil {
			t.Fatalf("line %d invalid json: %v", i, err)
		}
		if ev.Seq <= last {
			t.Fatalf("line %d seq %d not greater than previous %d", i, ev.Seq, last)
		}
		last = ev.Seq
	}
	if last != n {
		t.Errorf("last seq = %d, want %d", last, n)
	}
}

func TestServerPreservesErrorField(t *testing.T) {
	var buf bytes.Buffer
	srv := NewServer(func(ctx context.Context, method string, params json.RawMessage) (any, *Error) {
		return nil, &Error{Code: "frp_port_in_use", Message: "listen port busy", Field: "listen_port"}
	}, &buf)
	input := `{"v":1,"id":5,"method":"frp.apply","params":{}}` + "\n"
	if err := srv.Serve(context.Background(), strings.NewReader(input)); err != nil {
		t.Fatalf("Serve: %v", err)
	}
	var resp Response
	if err := json.Unmarshal(bytes.TrimSpace(buf.Bytes()), &resp); err != nil {
		t.Fatalf("unmarshal response %q: %v", buf.String(), err)
	}
	if resp.OK || resp.Error == nil {
		t.Fatalf("expected error response, got %+v", resp)
	}
	if resp.Error.Code != "frp_port_in_use" || resp.Error.Field != "listen_port" {
		t.Fatalf("field not preserved over IPC: %+v", resp.Error)
	}
}

func TestDecodeRequestAcceptsUTF8BOM(t *testing.T) {
	// Windows PowerShell 5.1's Process.StandardInput StreamWriter emits a
	// UTF-8 BOM on the first write. The sidecar must still accept that first
	// frame instead of answering invalid_json and stalling the caller forever.
	line := append([]byte{0xEF, 0xBB, 0xBF}, []byte(`{"v":1,"id":42,"method":"system.status","params":{}}`)...)
	req, apiErr := DecodeRequest(line)
	if apiErr != nil {
		t.Fatalf("DecodeRequest with BOM: %v", apiErr)
	}
	if req.ID != 42 || req.Method != "system.status" {
		t.Fatalf("unexpected request: %+v", req)
	}
}

func TestServerAcceptsBOMOnFirstFrame(t *testing.T) {
	var buf bytes.Buffer
	srv := NewServer(func(ctx context.Context, method string, params json.RawMessage) (any, *Error) {
		return map[string]any{"ok": true}, nil
	}, &buf)
	input := "\xEF\xBB\xBF" + `{"v":1,"id":1,"method":"system.status","params":{}}` + "\n" +
		`{"v":1,"id":2,"method":"system.status","params":{}}` + "\n"
	if err := srv.Serve(context.Background(), strings.NewReader(input)); err != nil {
		t.Fatalf("Serve: %v", err)
	}
	lines := strings.Split(strings.TrimSpace(buf.String()), "\n")
	if len(lines) != 2 {
		t.Fatalf("responses = %q, want 2", buf.String())
	}
	got := map[uint64]bool{}
	for i, line := range lines {
		var resp Response
		if err := json.Unmarshal([]byte(line), &resp); err != nil {
			t.Fatalf("unmarshal response %d: %v", i, err)
		}
		if !resp.OK {
			t.Fatalf("response %d = %+v, want ok", i, resp)
		}
		got[resp.ID] = true
	}
	// Handlers run concurrently, so responses can be out of order.
	if !got[1] || !got[2] {
		t.Fatalf("response ids = %v, want 1 and 2", got)
	}
}
