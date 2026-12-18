package main

import (
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"strings"
)

// scenarioNodeReuse models CDP node ids across separate CLI calls:
//
//   - Node ids are call-local and restart at 1 for every invocation, so the
//     same numeric id (e.g. 1) is reused for a different selector in the next
//     call.
//   - A selector resolves to a node id within the current call. Node-based
//     queries must resolve a selector in the same call and then query; passing
//     a node id issued by a previous call fails with `stale_node_id`.
//   - DOM.* requires DOM enabled in the same call, CSS.* requires DOM and CSS
//     enabled, Performance.* requires Performance enabled. `CSS.enable` itself
//     requires DOM enabled first (matches the real runtime). Enabling happens
//     on demand inside the invocation (steps `DOM.enable`, `CSS.enable`,
//     `Performance.enable`, or `{"enable":"DOM"}`, or `{"domains":[...]}`).
//   - Passing both a selector and a node_id checks they agree; a cached id
//     that now belongs to another selector fails with `node_id_mismatch`.
//
// State (call index and the previous call's node-id owners) persists in
// FAKEEGO_STATE_FILE so the reuse is observable across CLI processes.
// FAKEEGO_ARGS shapes:
//
//	{"steps":[{"method":"DOM.enable"},{"method":"DOM.getDocument"},
//	          {"method":"DOM.describeNode","selector":"#first"}]}
//
// or a single step using top-level method/selector/node_id/enable/domains.

type cdpStep struct {
	Method   string   `json:"method"`
	Selector string   `json:"selector,omitempty"`
	NodeID   *int     `json:"node_id,omitempty"`
	Enable   string   `json:"enable,omitempty"`
	Domains  []string `json:"domains,omitempty"`
}

type nodeReuseArgs struct {
	Steps    []cdpStep `json:"steps"`
	Method   string    `json:"method"`
	Selector string    `json:"selector"`
	NodeID   *int      `json:"node_id"`
	Enable   string    `json:"enable"`
	Domains  []string  `json:"domains"`
}

type nodeReuseState struct {
	CallIndex  int               `json:"call_index"`
	LastOwners map[string]string `json:"last_owners"`
}

type nodeReuseOutcome struct {
	OK        bool            `json:"ok"`
	Op        string          `json:"op,omitempty"`
	CallIndex int             `json:"call_index"`
	Steps     []cdpStepResult `json:"steps,omitempty"`
	Data      json.RawMessage `json:"data,omitempty"`
	Error     *resultError    `json:"error,omitempty"`
}

type cdpStepResult struct {
	OK                bool         `json:"ok"`
	Method            string       `json:"method"`
	Selector          string       `json:"selector,omitempty"`
	NodeID            *int         `json:"node_id,omitempty"`
	ResolvedSelector  string       `json:"resolved_selector,omitempty"`
	CallIndex         int          `json:"call_index,omitempty"`
	ReusedAcrossCalls bool         `json:"reused_across_calls,omitempty"`
	EnabledDomains    []string     `json:"enabled_domains,omitempty"`
	Error             *resultError `json:"error,omitempty"`
}

type nodeReuseCall struct {
	callIndex    int
	prevOwners   map[string]string
	enabled      map[string]bool
	idBySelector map[string]int
	selectorByID map[string]string
	nextID       int
}

func scenarioNodeReuse(sc script) int {
	statePath := strings.TrimSpace(os.Getenv("FAKEEGO_STATE_FILE"))
	state := nodeReuseState{LastOwners: map[string]string{}}
	if statePath != "" {
		if data, err := os.ReadFile(statePath); err == nil {
			_ = json.Unmarshal(data, &state)
		}
	}
	if state.LastOwners == nil {
		state.LastOwners = map[string]string{}
	}
	state.CallIndex++
	callIndex := state.CallIndex

	var args nodeReuseArgs
	if err := json.Unmarshal(sc.Args, &args); err != nil {
		return emitNodeReuseResult(sc.Marker, nodeReuseOutcome{
			CallIndex: callIndex,
			Error:     &resultError{Code: "invalid_args", Message: err.Error()},
		})
	}
	steps := args.Steps
	if len(steps) == 0 && (args.Method != "" || args.Enable != "" || len(args.Domains) > 0 || args.Selector != "" || args.NodeID != nil) {
		steps = []cdpStep{{
			Method:   args.Method,
			Selector: args.Selector,
			NodeID:   args.NodeID,
			Enable:   args.Enable,
			Domains:  args.Domains,
		}}
	}
	if len(steps) == 0 {
		return emitNodeReuseResult(sc.Marker, nodeReuseOutcome{
			CallIndex: callIndex,
			Error:     &resultError{Code: "invalid_args", Message: "no steps or method provided"},
		})
	}

	call := &nodeReuseCall{
		callIndex:    callIndex,
		prevOwners:   state.LastOwners,
		enabled:      map[string]bool{},
		idBySelector: map[string]int{},
		selectorByID: map[string]string{},
		nextID:       1,
	}
	results := make([]cdpStepResult, 0, len(steps))
	var firstErr *resultError
	for _, step := range steps {
		res := call.runStep(step)
		results = append(results, res)
		if !res.OK && firstErr == nil {
			firstErr = res.Error
		}
	}

	state.LastOwners = call.selectorByID
	if statePath != "" {
		if data, err := json.Marshal(state); err == nil {
			_ = os.WriteFile(statePath, data, 0o600)
		}
	}
	dataPayload, _ := json.Marshal(struct {
		CallIndex int             `json:"call_index"`
		Steps     []cdpStepResult `json:"steps"`
	}{CallIndex: callIndex, Steps: results})
	return emitNodeReuseResult(sc.Marker, nodeReuseOutcome{
		OK:        firstErr == nil,
		Op:        sc.Op,
		CallIndex: callIndex,
		Steps:     results,
		Data:      dataPayload,
		Error:     firstErr,
	})
}

func validDomain(domain string) bool {
	switch domain {
	case "DOM", "CSS", "Performance":
		return true
	default:
		return false
	}
}

func requiredDomains(method string) []string {
	switch {
	case strings.HasPrefix(method, "DOM."):
		return []string{"DOM"}
	case strings.HasPrefix(method, "CSS."):
		return []string{"DOM", "CSS"}
	case strings.HasPrefix(method, "Performance."):
		return []string{"Performance"}
	default:
		return nil
	}
}

func (c *nodeReuseCall) errorResult(method, code, message string) cdpStepResult {
	return cdpStepResult{
		OK:     false,
		Method: method,
		Error:  &resultError{Code: code, Message: message},
	}
}

func (c *nodeReuseCall) resolveSelector(selector string) int {
	if id, ok := c.idBySelector[selector]; ok {
		return id
	}
	id := c.nextID
	c.nextID++
	c.idBySelector[selector] = id
	c.selectorByID[strconv.Itoa(id)] = selector
	return id
}

func (c *nodeReuseCall) okResult(method, selector string, id int) cdpStepResult {
	idCopy := id
	prev, hadPrev := c.prevOwners[strconv.Itoa(id)]
	return cdpStepResult{
		OK:                true,
		Method:            method,
		Selector:          selector,
		NodeID:            &idCopy,
		ResolvedSelector:  selector,
		CallIndex:         c.callIndex,
		ReusedAcrossCalls: hadPrev && prev != selector,
	}
}

func (c *nodeReuseCall) runStep(step cdpStep) cdpStepResult {
	if step.Enable != "" || len(step.Domains) > 0 {
		return c.enableStep(step)
	}
	method := strings.TrimSpace(step.Method)
	if method == "" {
		return c.errorResult(method, "invalid_args", "step is missing method")
	}
	if strings.HasSuffix(method, ".enable") {
		domain := strings.TrimSuffix(method, ".enable")
		if !validDomain(domain) {
			return c.errorResult(method, "unknown_domain", "unknown domain "+domain)
		}
		if domain == "CSS" && !c.enabled["DOM"] {
			return c.errorResult(method, "domain_not_enabled", "enable DOM in the same call before CSS.enable")
		}
		c.enabled[domain] = true
		return cdpStepResult{OK: true, Method: method, CallIndex: c.callIndex}
	}
	var missing []string
	for _, domain := range requiredDomains(method) {
		if !c.enabled[domain] {
			missing = append(missing, domain)
		}
	}
	if len(missing) > 0 {
		return c.errorResult(
			method,
			"domain_not_enabled",
			"enable "+strings.Join(missing, ",")+" in the same call before "+method,
		)
	}

	if step.NodeID != nil {
		idKey := strconv.Itoa(*step.NodeID)
		owner, ok := c.selectorByID[idKey]
		if step.Selector != "" {
			resolvedID := c.resolveSelector(step.Selector)
			if resolvedID != *step.NodeID {
				res := c.errorResult(
					method,
					"node_id_mismatch",
					fmt.Sprintf(
						"node_id %d does not match selector %q (resolved node_id %d)",
						*step.NodeID, step.Selector, resolvedID,
					),
				)
				if ok {
					res.ResolvedSelector = owner
				}
				return res
			}
			return c.okResult(method, step.Selector, resolvedID)
		}
		if !ok {
			return c.errorResult(
				method,
				"stale_node_id",
				fmt.Sprintf(
					"node_id %d was not resolved in call %d; node ids are reused across calls, resolve by selector in the same call first",
					*step.NodeID, c.callIndex,
				),
			)
		}
		return c.okResult(method, owner, *step.NodeID)
	}
	if step.Selector != "" {
		id := c.resolveSelector(step.Selector)
		return c.okResult(method, step.Selector, id)
	}
	return cdpStepResult{OK: true, Method: method, CallIndex: c.callIndex}
}

func (c *nodeReuseCall) enableStep(step cdpStep) cdpStepResult {
	var domains []string
	if strings.TrimSpace(step.Enable) != "" {
		domains = append(domains, strings.TrimSpace(step.Enable))
	}
	for _, domain := range step.Domains {
		domain = strings.TrimSpace(domain)
		if domain != "" {
			domains = append(domains, domain)
		}
	}
	for _, domain := range domains {
		if !validDomain(domain) {
			return c.errorResult("enable", "unknown_domain", "unknown domain "+domain)
		}
		if domain == "CSS" && !c.enabled["DOM"] {
			return c.errorResult("enable", "domain_not_enabled", "enable DOM in the same call before CSS.enable")
		}
		c.enabled[domain] = true
	}
	return cdpStepResult{
		OK:             true,
		Method:         "enable",
		CallIndex:      c.callIndex,
		EnabledDomains: domains,
	}
}

func emitNodeReuseResult(marker string, outcome nodeReuseOutcome) int {
	data, err := json.Marshal(outcome)
	if err != nil {
		fmt.Fprintf(os.Stderr, "Error: fakeego marshal node_reuse result: %v\n", err)
		return 1
	}
	fmt.Fprintf(os.Stderr, "%s%s\n", marker, data)
	return 0
}
