// Package buildinfo exposes version metadata for the Go binaries. Values are
// overridable at link time with -ldflags "-X ...".
package buildinfo

// DefaultVersion is the internal package version for the M0/M1 line.
const DefaultVersion = "0.1.0-internal.1"

var (
	// Version is the release version, overridable with -X.
	Version = DefaultVersion
	// Commit is the git revision, overridable with -X.
	Commit = "unknown"
	// BuildTime is the UTC build timestamp, overridable with -X.
	BuildTime = "unknown"
)

// Info is the JSON-serialisable version metadata shared over IPC and status.
type Info struct {
	Version   string `json:"version"`
	Commit    string `json:"commit"`
	BuildTime string `json:"build_time"`
}

// Current returns the build metadata for this process.
func Current() Info {
	return Info{Version: Version, Commit: Commit, BuildTime: BuildTime}
}
