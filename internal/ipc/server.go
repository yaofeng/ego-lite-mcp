package ipc

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"sync"
	"sync/atomic"
	"time"
)

// Handler processes one IPC request. Returning a *Error produces an ok=false
// response; any other value is returned as result.
type Handler func(ctx context.Context, method string, params json.RawMessage) (any, *Error)

// Server is the parent-side NDJSON control server over stdin/stdout.
type Server struct {
	handler Handler

	outMu sync.Mutex
	out   *bufio.Writer

	seq atomic.Uint64

	wg             sync.WaitGroup
	shutdownOnce   sync.Once
	shutdownCh     chan struct{}
	onShutdown     func()
	onShutdownMu   sync.Mutex
	onShutdownOnce sync.Once
}

// NewServer builds a server writing NDJSON frames to out.
func NewServer(handler Handler, out io.Writer) *Server {
	return &Server{
		handler:    handler,
		out:        bufio.NewWriter(out),
		shutdownCh: make(chan struct{}),
	}
}

// SetOnShutdown registers a callback invoked once when shutdown starts
// (stdin EOF, system.shutdown response, or context cancellation).
func (s *Server) SetOnShutdown(fn func()) {
	s.onShutdownMu.Lock()
	s.onShutdown = fn
	s.onShutdownMu.Unlock()
}

func (s *Server) fireShutdownHook() {
	s.onShutdownOnce.Do(func() {
		s.onShutdownMu.Lock()
		fn := s.onShutdown
		s.onShutdownMu.Unlock()
		if fn != nil {
			fn()
		}
	})
}

// RequestShutdown triggers the shutdown sequence.
func (s *Server) RequestShutdown() {
	s.shutdownOnce.Do(func() {
		close(s.shutdownCh)
	})
	s.fireShutdownHook()
}

func (s *Server) writeLine(v any) {
	line, err := EncodeLine(v)
	if err != nil {
		fmt.Fprintf(os.Stderr, "egomcp ipc: encode frame: %v\n", err)
		return
	}
	s.outMu.Lock()
	defer s.outMu.Unlock()
	if _, err := s.out.Write(line); err != nil {
		fmt.Fprintf(os.Stderr, "egomcp ipc: write: %v\n", err)
		return
	}
	if err := s.out.Flush(); err != nil {
		fmt.Fprintf(os.Stderr, "egomcp ipc: flush: %v\n", err)
	}
}

// Emit writes a sidecar-initiated event with the next sequence number.
// Sequence assignment and the write share outMu so concurrent emitters can
// never deliver event N+1 ahead of event N.
func (s *Server) Emit(name string, data any) {
	s.outMu.Lock()
	defer s.outMu.Unlock()
	line, err := EncodeLine(NewEvent(s.seq.Add(1), name, data))
	if err != nil {
		fmt.Fprintf(os.Stderr, "egomcp ipc: encode frame: %v\n", err)
		return
	}
	if _, err := s.out.Write(line); err != nil {
		fmt.Fprintf(os.Stderr, "egomcp ipc: write: %v\n", err)
		return
	}
	if err := s.out.Flush(); err != nil {
		fmt.Fprintf(os.Stderr, "egomcp ipc: flush: %v\n", err)
	}
}

func (s *Server) handleLine(ctx context.Context, line []byte) {
	req, apiErr := DecodeRequest(line)
	if apiErr != nil {
		var probe struct {
			ID uint64 `json:"id"`
		}
		_ = json.Unmarshal(bytes.TrimSpace(line), &probe)
		s.writeLine(NewErrorResponse(probe.ID, apiErr.Code, apiErr.Message))
		return
	}
	s.wg.Add(1)
	go func() {
		defer s.wg.Done()
		result, err := s.handler(ctx, req.Method, req.Params)
		if err != nil {
			s.writeLine(Response{V: Version, ID: req.ID, OK: false, Error: err})
			return
		}
		s.writeLine(NewOKResponse(req.ID, result))
		if req.Method == "system.shutdown" {
			s.RequestShutdown()
		}
	}()
}

// Serve processes request lines from stdin until EOF, a shutdown request, or
// context cancellation, then waits (bounded) for in-flight handlers.
func (s *Server) Serve(ctx context.Context, stdin io.Reader) error {
	lines := make(chan []byte)
	go func() {
		scanner := bufio.NewScanner(stdin)
		scanner.Buffer(make([]byte, 0, 64*1024), 4*1024*1024)
		for scanner.Scan() {
			line := append([]byte(nil), scanner.Bytes()...)
			select {
			case lines <- line:
			case <-s.shutdownCh:
				return
			case <-ctx.Done():
				return
			}
		}
		if err := scanner.Err(); err != nil {
			fmt.Fprintf(os.Stderr, "egomcp ipc: stdin read error: %v\n", err)
		}
		close(lines)
	}()

	for {
		select {
		case line, ok := <-lines:
			if !ok {
				s.RequestShutdown()
				s.drain()
				return nil
			}
			s.handleLine(ctx, line)
		case <-s.shutdownCh:
			s.drain()
			return nil
		case <-ctx.Done():
			s.RequestShutdown()
			s.drain()
			return ctx.Err()
		}
	}
}

func (s *Server) drain() {
	done := make(chan struct{})
	go func() {
		s.wg.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(1200 * time.Millisecond):
		fmt.Fprintln(os.Stderr, "egomcp ipc: handler drain timed out")
	}
}
