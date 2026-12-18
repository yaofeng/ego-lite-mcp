// Command egomcp is the Go sidecar entry point. This M0 scaffold only reports
// build metadata; the NDJSON IPC server and process runner arrive in the S1
// prototype.
package main

import (
	"flag"
	"fmt"
	"os"

	"github.com/yaofeng/ego-lite-mcp/internal/buildinfo"
)

func main() {
	showVersion := flag.Bool("version", false, "print version and exit")
	flag.Parse()
	info := buildinfo.Current()
	if *showVersion {
		fmt.Printf("egomcp %s (commit %s, built %s)\n", info.Version, info.Commit, info.BuildTime)
		return
	}
	fmt.Fprintln(os.Stderr, "egomcp: M0 scaffold (IPC server lands with the S1 prototype)")
}
