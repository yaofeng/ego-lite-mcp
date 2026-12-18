package ego

import (
	"context"
	"os"
	"os/exec"
	"regexp"
	"strconv"
	"strings"
	"time"
)

// MinSkillVersion is the minimum official guide version supported.
const MinSkillVersion = "2.3.0"

// DoctorCheck is one diagnostic check result.
type DoctorCheck struct {
	Name   string `json:"name"`
	OK     bool   `json:"ok"`
	Detail string `json:"detail"`
}

// DoctorReport summarizes CLI/runtime compatibility checks.
type DoctorReport struct {
	CLIPath         string        `json:"cli_path"`
	CLIAvailable    bool          `json:"cli_available"`
	RunVersion      string        `json:"run_version"`
	DiskVersion     string        `json:"disk_version"`
	SkillVersion    string        `json:"skill_version"`
	SkillCompatible bool          `json:"skill_compatible"`
	ProbeOK         bool          `json:"probe_ok"`
	Compatible      bool          `json:"compatible"`
	Warnings        []string      `json:"warnings"`
	Checks          []DoctorCheck `json:"checks"`
}

var versionRe = regexp.MustCompile(`(\d+)\.(\d+)\.(\d+)`)

func parseVersion(s string) (string, []int) {
	m := versionRe.FindStringSubmatch(s)
	if m == nil {
		return "", nil
	}
	nums := make([]int, 3)
	for i := 0; i < 3; i++ {
		nums[i], _ = strconv.Atoi(m[i+1])
	}
	return m[0], nums
}

func versionAtLeast(have, want []int) bool {
	if len(have) < 3 || len(want) < 3 {
		return false
	}
	for i := 0; i < 3; i++ {
		if have[i] != want[i] {
			return have[i] > want[i]
		}
	}
	return true
}

// Doctor checks CLI presence/version, guide version, disk-vs-running version
// consistency and a minimal probe invocation.
func Doctor(ctx context.Context, runner Runner, cliPath string) DoctorReport {
	report := DoctorReport{CLIPath: cliPath, Warnings: []string{}}
	addCheck := func(name string, ok bool, detail string) {
		report.Checks = append(report.Checks, DoctorCheck{Name: name, OK: ok, Detail: detail})
	}
	if strings.TrimSpace(cliPath) == "" {
		report.Warnings = append(report.Warnings, "ego-browser CLI path is not configured")
		addCheck("cli", false, "not configured")
		return report
	}
	info, err := os.Stat(cliPath)
	if err != nil {
		if _, lookErr := exec.LookPath(cliPath); lookErr != nil {
			report.Warnings = append(report.Warnings, "ego-browser CLI not found: "+cliPath)
			addCheck("cli", false, "not found")
			return report
		}
	} else if info.IsDir() {
		report.Warnings = append(report.Warnings, "ego-browser CLI path is a directory")
		addCheck("cli", false, "path is a directory")
		return report
	}
	report.CLIAvailable = true
	addCheck("cli", true, cliPath)

	runCmd := func(args ...string) (string, error) {
		cctx, cancel := context.WithTimeout(ctx, 10*time.Second)
		defer cancel()
		cmd := exec.CommandContext(cctx, cliPath, args...)
		out, err := cmd.CombinedOutput()
		return string(out), err
	}

	if out, err := runCmd("--version"); err == nil {
		if v, _ := parseVersion(out); v != "" {
			report.RunVersion = v
			addCheck("version", true, v)
		} else {
			addCheck("version", false, "could not parse --version output")
			report.Warnings = append(report.Warnings, "could not parse ego-browser --version output")
		}
	} else {
		addCheck("version", false, "ego-browser --version failed")
		report.Warnings = append(report.Warnings, "ego-browser --version failed")
	}

	minSkill, minNums := parseVersion(MinSkillVersion)
	_ = minSkill
	if out, err := runCmd("skill"); err == nil {
		if v, nums := parseVersion(out); v != "" {
			report.SkillVersion = v
			report.SkillCompatible = versionAtLeast(nums, minNums)
			if report.SkillCompatible {
				addCheck("skill", true, v)
			} else {
				addCheck("skill", false, v+" older than "+MinSkillVersion)
				report.Warnings = append(report.Warnings, "official guide version "+v+" is older than "+MinSkillVersion)
			}
		} else {
			addCheck("skill", false, "could not parse skill output")
			report.Warnings = append(report.Warnings, "could not parse ego-browser skill output")
		}
	} else {
		addCheck("skill", false, "ego-browser skill failed")
		report.Warnings = append(report.Warnings, "ego-browser skill failed")
	}

	report.DiskVersion = strings.TrimSpace(os.Getenv("EGOMCP_DISK_VERSION"))
	if report.DiskVersion != "" && report.RunVersion != "" && report.DiskVersion != report.RunVersion {
		report.Warnings = append(report.Warnings, "disk app version "+report.DiskVersion+" differs from running CLI version "+report.RunVersion)
		addCheck("disk_version", true, "mismatch: disk "+report.DiskVersion+" vs running "+report.RunVersion)
	} else if report.DiskVersion != "" {
		addCheck("disk_version", true, report.DiskVersion)
	}

	if runner != nil {
		adapter := NewAdapter(runner)
		probeCtx, cancel := context.WithTimeout(ctx, 30*time.Second)
		res, opErr := adapter.RunOp(probeCtx, "probe", map[string]any{"doctor": true}, 15*time.Second, nil)
		cancel()
		if opErr == nil && !res.HandedOff() {
			report.ProbeOK = true
			addCheck("probe", true, "ok")
		} else {
			detail := "probe failed"
			if opErr != nil {
				detail = opErr.Error()
			}
			addCheck("probe", false, detail)
			report.Warnings = append(report.Warnings, "probe failed: "+detail)
		}
	} else {
		addCheck("probe", false, "no runner configured")
		report.Warnings = append(report.Warnings, "probe skipped: no runner configured")
	}

	report.Compatible = report.CLIAvailable && report.ProbeOK && report.SkillCompatible
	return report
}
