// Command egomcp is the Go sidecar of EgoLite MCP. It runs the MCP Streamable
// HTTP server on the configured listen address and exposes the local NDJSON
// control protocol (IPC) over stdin/stdout.
package main

import (
	"context"
	"flag"
	"fmt"
	"os"
	"os/signal"
	"syscall"

	"github.com/yaofeng/ego-lite-mcp/internal/app"
	"github.com/yaofeng/ego-lite-mcp/internal/buildinfo"
	"github.com/yaofeng/ego-lite-mcp/internal/ipc"
)

func main() {
	dataDir := flag.String("data-dir", os.Getenv("EGOMCP_DATA_DIR"), "data directory (default: per-OS app data dir)")
	listen := flag.String("listen", os.Getenv("EGOMCP_LISTEN_ADDR"), "listen host:port override")
	egoPath := flag.String("ego-browser", os.Getenv("EGOMCP_EGO_BROWSER_PATH"), "path to the ego-browser executable")
	showVersion := flag.Bool("version", false, "print version and exit")
	flag.Parse()

	if *showVersion {
		info := buildinfo.Current()
		fmt.Printf("egomcp %s (commit %s, built %s)\n", info.Version, info.Commit, info.BuildTime)
		return
	}

	application, err := app.Open(app.Options{
		DataDir:            *dataDir,
		EgoBrowserPath:     *egoPath,
		ListenAddrOverride: *listen,
	})
	if err != nil {
		fmt.Fprintf(os.Stderr, "egomcp: %v\n", err)
		os.Exit(1)
	}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	srv := ipc.NewServer(application.DispatchIPC, os.Stdout)
	application.SetEmit(srv.Emit)
	srv.SetOnShutdown(application.CancelRunning)

	info := buildinfo.Current()
	srv.Emit("service.started", map[string]any{"version": info.Version, "pid": os.Getpid()})

	sigCh := make(chan os.Signal, 2)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(sigCh)
	go func() {
		select {
		case sig := <-sigCh:
			fmt.Fprintf(os.Stderr, "egomcp: signal %v; shutting down\n", sig)
			cancel()
		case <-ctx.Done():
		}
	}()

	_ = srv.Serve(ctx, os.Stdin)
	application.Shutdown(context.Background())
}
