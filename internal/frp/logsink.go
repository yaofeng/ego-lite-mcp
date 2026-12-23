package frp

import (
	"io"
	"sync"

	frplog "github.com/fatedier/frp/pkg/util/log"
	goliblog "github.com/fatedier/golib/log"
)

// frpLogSink owns the rotate-file writer backing frp's process-global logger.
// frp's InitLogger creates the writer internally and never exposes a way to
// close it, which leaks the open file handle for the life of the process; on
// Windows an open file cannot be removed, so the data directory could not be
// deleted after stopping frps. Owning the writer lets the Manager detach the
// global logger and close the file whenever frps stops or fails to start.
type frpLogSink struct {
	mu     sync.Mutex
	writer *goliblog.RotateFileWriter
	closed bool
}

func newFRPLogSink(path string) *frpLogSink {
	writer := goliblog.NewRotateFileWriter(goliblog.RotateFileConfig{
		FileName: path,
		Mode:     goliblog.RotateFileModeDaily,
		MaxDays:  7,
	})
	writer.Init()
	return &frpLogSink{writer: writer}
}

// Write matches RotateFileWriter's output behavior. After Close it drops data
// instead of letting RotateFileWriter lazily reopen the file on a late log
// call from a shutting-down frps goroutine.
func (s *frpLogSink) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return len(p), nil
	}
	return s.writer.Write(p)
}

func (s *frpLogSink) Close() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return nil
	}
	s.closed = true
	return s.writer.Close()
}

// attachFRPLogSink routes the process-global frp logger to sink. A nil sink
// detaches the logger so late writes are discarded instead of recreating the
// log file.
func attachFRPLogSink(sink *frpLogSink) {
	if sink == nil {
		frplog.Logger = frplog.Logger.WithOptions(goliblog.WithOutput(io.Discard))
		return
	}
	frplog.Logger = frplog.Logger.WithOptions(
		goliblog.WithOutput(sink),
		goliblog.WithLevel(goliblog.InfoLevel),
	)
}

func (m *Manager) openFRPLogLocked(logPath string) {
	m.closeFRPLogLocked()
	m.logSink = newFRPLogSink(logPath)
	attachFRPLogSink(m.logSink)
}

// closeFRPLogLocked detaches the global logger first, then closes the file so
// writes racing with shutdown never touch a closed writer. Caller holds m.mu.
func (m *Manager) closeFRPLogLocked() {
	if m.logSink == nil {
		return
	}
	attachFRPLogSink(nil)
	_ = m.logSink.Close()
	m.logSink = nil
}
