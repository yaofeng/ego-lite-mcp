package policy

import (
	"encoding/json"
	"fmt"
	"math"
	"sort"
	"strings"
)

const (
	CDPMaxParamsBytes   = 16 * 1024
	CDPMaxResultBytes   = 256 * 1024
	CDPSelectorMaxLen   = 512
	CDPMaxDepth         = 10
	CDPViewportMinDim   = 1
	CDPViewportMaxDim   = 4096
	CDPViewportMinScale = 0.0 // exclusive
	CDPViewportMaxScale = 4.0

	CDPUserAgentMaxLen       = 1024
	CDPLanguageListMaxLen    = 256
	CDPPlatformMaxLen        = 64
	CDPBrandMaxLen           = 64
	CDPVersionMaxLen         = 64
	CDPPlatformVersionMaxLen = 128
	CDPArchitectureMaxLen    = 64
	CDPModelMaxLen           = 128
	CDPBitnessMaxLen         = 16
	CDPMaxBrands             = 8
	CDPMaxFormFactors        = 3
	CDPTouchMinPoints        = 1
	CDPTouchMaxPoints        = 10

	// CDPMethodSetDeviceMetrics, CDPMethodClearDeviceMetrics,
	// CDPMethodSetUserAgent and CDPMethodSetTouch are the emulation methods
	// that mutate the active tab's device emulation.
	CDPMethodSetDeviceMetrics   = "Emulation.setDeviceMetricsOverride"
	CDPMethodClearDeviceMetrics = "Emulation.clearDeviceMetricsOverride"
	CDPMethodSetUserAgent       = "Network.setUserAgentOverride"
	CDPMethodSetTouch           = "Emulation.setTouchEmulationEnabled"
)

// ScreenOrientation is a validated screenOrientation payload.
type ScreenOrientation struct {
	Type  string `json:"type"`
	Angle int    `json:"angle"`
}

// DeviceMetrics is a validated Emulation.setDeviceMetricsOverride payload.
type DeviceMetrics struct {
	Width             int                `json:"width"`
	Height            int                `json:"height"`
	DeviceScaleFactor float64            `json:"deviceScaleFactor"`
	Mobile            bool               `json:"mobile"`
	ScreenWidth       int                `json:"screenWidth,omitempty"`
	ScreenHeight      int                `json:"screenHeight,omitempty"`
	ScreenOrientation *ScreenOrientation `json:"screenOrientation,omitempty"`
}

// UserAgentBrand is one entry in User-Agent Client Hints brand lists.
type UserAgentBrand struct {
	Brand   string `json:"brand"`
	Version string `json:"version"`
}

// UserAgentMetadata is a validated userAgentMetadata payload.
type UserAgentMetadata struct {
	Brands          []UserAgentBrand `json:"brands"`
	FullVersionList []UserAgentBrand `json:"fullVersionList,omitempty"`
	Platform        string           `json:"platform"`
	PlatformVersion string           `json:"platformVersion"`
	Architecture    string           `json:"architecture"`
	Model           string           `json:"model"`
	Mobile          bool             `json:"mobile"`
	Bitness         string           `json:"bitness,omitempty"`
	WoW64           *bool            `json:"wow64,omitempty"`
	FormFactors     []string         `json:"formFactors,omitempty"`
}

// UserAgentOverride is a validated Network.setUserAgentOverride payload.
// UserAgent == "" with no other fields is the reset operation.
type UserAgentOverride struct {
	UserAgent         string             `json:"userAgent"`
	AcceptLanguage    string             `json:"acceptLanguage,omitempty"`
	Platform          string             `json:"platform,omitempty"`
	UserAgentMetadata *UserAgentMetadata `json:"userAgentMetadata,omitempty"`
}

// TouchEmulation is a validated Emulation.setTouchEmulationEnabled payload.
type TouchEmulation struct {
	Enabled        bool `json:"enabled"`
	MaxTouchPoints int  `json:"maxTouchPoints,omitempty"`
}

// EmulationProfile is the per-target emulation state replayed inside each
// runtime round. Components are independent and may be cleared separately.
type EmulationProfile struct {
	UserAgent *UserAgentOverride `json:"user_agent,omitempty"`
	Touch     *TouchEmulation    `json:"touch,omitempty"`
	Metrics   *DeviceMetrics     `json:"metrics,omitempty"`
}

// Empty reports whether the profile has no active emulation component.
func (p EmulationProfile) Empty() bool {
	return p.UserAgent == nil && p.Touch == nil && p.Metrics == nil
}

// CDPCommand is a validated whitelisted CDP command.
type CDPCommand struct {
	Method        string
	Params        map[string]any
	ParamKeys     []string
	ParamsBytes   int
	DeviceMetrics *DeviceMetrics
	UserAgent     *UserAgentOverride
	Touch         *TouchEmulation
}

// cdpMethodSpec describes one whitelisted method. Externally only these
// methods are accepted (Network.getCookies was removed per Athena's approval;
// the Emulation device-metrics methods and the controlled mobile-emulation
// methods were added later); node queries take a selector so the adapter can
// enable the needed domains and re-resolve the node inside the same call.
type cdpMethodSpec struct {
	allowDepth    bool
	selector      bool
	depthOnly     bool
	viewportSet   bool
	viewportClear bool
	userAgentSet  bool
	touchSet      bool
	forwardParams bool
}

var cdpWhitelist = map[string]cdpMethodSpec{
	"Browser.getVersion":          {},
	"Page.getLayoutMetrics":       {},
	"Page.getNavigationHistory":   {},
	"DOM.getDocument":             {allowDepth: true},
	"DOM.describeNode":            {selector: true, allowDepth: true},
	"DOM.getBoxModel":             {selector: true},
	"CSS.getComputedStyleForNode": {selector: true},
	"Performance.getMetrics":      {},
	"Runtime.getHeapUsage":        {},
	CDPMethodSetDeviceMetrics:     {viewportSet: true, forwardParams: true},
	CDPMethodClearDeviceMetrics:   {viewportClear: true, forwardParams: true},
	CDPMethodSetUserAgent:         {userAgentSet: true, forwardParams: true},
	CDPMethodSetTouch:             {touchSet: true, forwardParams: true},
}

// CDPWhitelistMethods returns all allowed method names in sorted order.
func CDPWhitelistMethods() []string {
	out := make([]string, 0, len(cdpWhitelist))
	for m := range cdpWhitelist {
		out = append(out, m)
	}
	sort.Strings(out)
	return out
}

// IsCDPMethodAllowed reports whether method is exactly whitelisted.
func IsCDPMethodAllowed(method string) bool {
	_, ok := cdpWhitelist[method]
	return ok
}

// IsCDPEmulationMutation reports whether method changes per-target emulation
// state. Explicit mutation calls must not pre-replay the previous state.
func IsCDPEmulationMutation(method string) bool {
	switch method {
	case CDPMethodSetDeviceMetrics, CDPMethodClearDeviceMetrics, CDPMethodSetUserAgent, CDPMethodSetTouch:
		return true
	default:
		return false
	}
}

// ValidateCDP validates a cdp_command request:
//   - exact, case-sensitive method, no surrounding whitespace;
//   - params object total size <= 16 KiB, additionalProperties forbidden per
//     method schema, selector-based node queries (selector 1..512 chars,
//     optional depth 0..10 where allowed; pierce and nodeId are rejected);
//   - Emulation.setDeviceMetricsOverride requires width/height (integers
//     1..4096), deviceScaleFactor (0 < dpr <= 4) and mobile (bool), with
//     optional paired screenWidth/screenHeight and screenOrientation;
//   - Emulation.clearDeviceMetricsOverride accepts only {};
//   - Network.setUserAgentOverride validates UA, language list, platform and
//     optional userAgentMetadata; empty userAgent alone resets;
//   - Emulation.setTouchEmulationEnabled validates enabled and restricted
//     maxTouchPoints (required 1..10 when enabled).
func ValidateCDP(method string, rawParams json.RawMessage) (CDPCommand, *ToolError) {
	if method != trimSpace(method) {
		return CDPCommand{}, ToolErr("cdp_command_not_allowed", "method must not contain surrounding whitespace")
	}
	spec, ok := cdpWhitelist[method]
	if !ok {
		return CDPCommand{}, ToolErr("cdp_command_not_allowed", "CDP method "+method+" is not allowed")
	}
	trimmed := trimSpaceBytes(rawParams)
	if len(trimmed) == 0 {
		trimmed = []byte("{}")
	}
	if len(trimmed) > CDPMaxParamsBytes {
		return CDPCommand{}, ToolErr("cdp_params_invalid", "params exceed 16 KiB limit")
	}
	var params map[string]any
	if err := json.Unmarshal(trimmed, &params); err != nil || params == nil {
		return CDPCommand{}, ToolErr("cdp_params_invalid", "params must be a JSON object")
	}
	allowed := map[string]bool{}
	if spec.allowDepth {
		allowed["depth"] = true
	}
	if spec.selector {
		allowed["selector"] = true
	}
	if spec.viewportSet {
		allowed["width"] = true
		allowed["height"] = true
		allowed["deviceScaleFactor"] = true
		allowed["mobile"] = true
		allowed["screenWidth"] = true
		allowed["screenHeight"] = true
		allowed["screenOrientation"] = true
	}
	if spec.userAgentSet {
		allowed["userAgent"] = true
		allowed["acceptLanguage"] = true
		allowed["platform"] = true
		allowed["userAgentMetadata"] = true
	}
	if spec.touchSet {
		allowed["enabled"] = true
		allowed["maxTouchPoints"] = true
	}
	for key := range params {
		if !allowed[key] {
			return CDPCommand{}, ToolErr("cdp_params_invalid", fmt.Sprintf("unexpected param %q for %s", key, method))
		}
	}
	if spec.selector {
		selRaw, present := params["selector"]
		sel, isStr := selRaw.(string)
		if !present || !isStr || sel == "" || len([]rune(sel)) > CDPSelectorMaxLen {
			return CDPCommand{}, ToolErr("cdp_params_invalid", "selector must be a string of 1..512 characters")
		}
	}
	if depthRaw, present := params["depth"]; present {
		depth, ok := intValue(depthRaw)
		if !ok || depth < 0 || depth > CDPMaxDepth {
			return CDPCommand{}, ToolErr("cdp_params_invalid", "depth must be an integer in 0..10")
		}
	}
	var metrics *DeviceMetrics
	if spec.viewportSet {
		parsed, terr := parseViewportParams(params)
		if terr != nil {
			return CDPCommand{}, terr
		}
		metrics = &parsed
	}
	var userAgent *UserAgentOverride
	if spec.userAgentSet {
		parsed, terr := parseUserAgentParams(params)
		if terr != nil {
			return CDPCommand{}, terr
		}
		userAgent = parsed
	}
	var touch *TouchEmulation
	if spec.touchSet {
		parsed, terr := parseTouchParams(params)
		if terr != nil {
			return CDPCommand{}, terr
		}
		touch = parsed
	}
	keys := make([]string, 0, len(params))
	for k := range params {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	cmd := CDPCommand{
		Method:        method,
		Params:        params,
		ParamKeys:     keys,
		ParamsBytes:   len(trimmed),
		DeviceMetrics: metrics,
		UserAgent:     userAgent,
		Touch:         touch,
	}
	return cmd, nil
}

func parseViewportParams(params map[string]any) (DeviceMetrics, *ToolError) {
	var m DeviceMetrics
	for _, dim := range []string{"width", "height"} {
		raw, present := params[dim]
		v, ok := intValue(raw)
		if !present || !ok || v < CDPViewportMinDim || v > CDPViewportMaxDim {
			return DeviceMetrics{}, ToolErr("cdp_params_invalid", dim+" must be an integer in 1..4096")
		}
		if dim == "width" {
			m.Width = v
		} else {
			m.Height = v
		}
	}
	scaleRaw, present := params["deviceScaleFactor"]
	scale, ok := scaleRaw.(float64)
	if !present || !ok || math.IsNaN(scale) || math.IsInf(scale, 0) || scale <= CDPViewportMinScale || scale > CDPViewportMaxScale {
		return DeviceMetrics{}, ToolErr("cdp_params_invalid", "deviceScaleFactor must be a number greater than 0 and at most 4")
	}
	mobile, ok := params["mobile"].(bool)
	if !ok {
		return DeviceMetrics{}, ToolErr("cdp_params_invalid", "mobile must be a boolean")
	}
	m.DeviceScaleFactor = scale
	m.Mobile = mobile

	swRaw, swPresent := params["screenWidth"]
	shRaw, shPresent := params["screenHeight"]
	if swPresent != shPresent {
		return DeviceMetrics{}, ToolErr("cdp_params_invalid", "screenWidth and screenHeight must be provided together")
	}
	if swPresent {
		sw, ok := intValue(swRaw)
		if !ok || sw < CDPViewportMinDim || sw > CDPViewportMaxDim {
			return DeviceMetrics{}, ToolErr("cdp_params_invalid", "screenWidth must be an integer in 1..4096")
		}
		sh, ok := intValue(shRaw)
		if !ok || sh < CDPViewportMinDim || sh > CDPViewportMaxDim {
			return DeviceMetrics{}, ToolErr("cdp_params_invalid", "screenHeight must be an integer in 1..4096")
		}
		m.ScreenWidth = sw
		m.ScreenHeight = sh
	}
	if oriRaw, present := params["screenOrientation"]; present {
		ori, terr := parseScreenOrientation(oriRaw, m.Width, m.Height, m.ScreenWidth, m.ScreenHeight, swPresent)
		if terr != nil {
			return DeviceMetrics{}, terr
		}
		m.ScreenOrientation = ori
	}
	return m, nil
}

func parseScreenOrientation(raw any, width, height, screenWidth, screenHeight int, hasScreen bool) (*ScreenOrientation, *ToolError) {
	obj, ok := raw.(map[string]any)
	if !ok || obj == nil {
		return nil, ToolErr("cdp_params_invalid", "screenOrientation must be an object")
	}
	for key := range obj {
		if key != "type" && key != "angle" {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("unexpected param %q for screenOrientation", key))
		}
	}
	typeRaw, typePresent := obj["type"]
	angleRaw, anglePresent := obj["angle"]
	typ, typeOK := typeRaw.(string)
	angle, angleOK := intValue(angleRaw)
	if !typePresent || !typeOK || !anglePresent || !angleOK {
		return nil, ToolErr("cdp_params_invalid", "screenOrientation requires string type and integer angle")
	}
	var wantAngle int
	var portrait bool
	switch typ {
	case "portraitPrimary":
		wantAngle, portrait = 0, true
	case "portraitSecondary":
		wantAngle, portrait = 180, true
	case "landscapePrimary":
		wantAngle, portrait = 90, false
	case "landscapeSecondary":
		wantAngle, portrait = 270, false
	default:
		return nil, ToolErr("cdp_params_invalid", "screenOrientation.type is invalid")
	}
	if angle != wantAngle {
		return nil, ToolErr("cdp_params_invalid", "screenOrientation.angle does not match type")
	}
	if portrait {
		if width > height {
			return nil, ToolErr("cdp_params_invalid", "portrait screenOrientation requires height >= width")
		}
		if hasScreen && screenWidth > screenHeight {
			return nil, ToolErr("cdp_params_invalid", "portrait screenOrientation requires screenHeight >= screenWidth")
		}
	} else {
		if width < height {
			return nil, ToolErr("cdp_params_invalid", "landscape screenOrientation requires width >= height")
		}
		if hasScreen && screenWidth < screenHeight {
			return nil, ToolErr("cdp_params_invalid", "landscape screenOrientation requires screenWidth >= screenHeight")
		}
	}
	return &ScreenOrientation{Type: typ, Angle: angle}, nil
}

func parseUserAgentParams(params map[string]any) (*UserAgentOverride, *ToolError) {
	raw, present := params["userAgent"]
	ua, ok := raw.(string)
	if !present || !ok {
		return nil, ToolErr("cdp_params_invalid", "userAgent must be a string")
	}
	if ua == "" {
		if len(params) != 1 {
			return nil, ToolErr("cdp_params_invalid", "empty userAgent reset must not include other parameters")
		}
		return &UserAgentOverride{UserAgent: ""}, nil
	}
	if !validBoundedText(ua, 1, CDPUserAgentMaxLen) {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgent must be a string of 1..%d characters", CDPUserAgentMaxLen))
	}
	out := &UserAgentOverride{UserAgent: ua}
	if rawLang, present := params["acceptLanguage"]; present {
		lang, ok := rawLang.(string)
		if !ok || !validLanguageList(lang) {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("acceptLanguage must be a comma-separated language list without q weights, 1..%d characters", CDPLanguageListMaxLen))
		}
		out.AcceptLanguage = lang
	}
	if rawPlatform, present := params["platform"]; present {
		platform, ok := rawPlatform.(string)
		if !ok || !validBoundedText(platform, 1, CDPPlatformMaxLen) {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("platform must be a string of 1..%d characters", CDPPlatformMaxLen))
		}
		out.Platform = platform
	}
	if rawMetadata, present := params["userAgentMetadata"]; present {
		metadata, terr := parseUserAgentMetadata(rawMetadata)
		if terr != nil {
			return nil, terr
		}
		out.UserAgentMetadata = metadata
	}
	return out, nil
}

func parseUserAgentMetadata(raw any) (*UserAgentMetadata, *ToolError) {
	obj, ok := raw.(map[string]any)
	if !ok || obj == nil {
		return nil, ToolErr("cdp_params_invalid", "userAgentMetadata must be an object")
	}
	allowed := map[string]bool{
		"brands": true, "fullVersionList": true, "platform": true,
		"platformVersion": true, "architecture": true, "model": true,
		"mobile": true, "bitness": true, "wow64": true, "formFactors": true,
	}
	for key := range obj {
		if !allowed[key] {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("unexpected param %q for userAgentMetadata", key))
		}
	}
	brandsRaw, present := obj["brands"]
	if !present {
		return nil, ToolErr("cdp_params_invalid", "userAgentMetadata.brands is required")
	}
	brands, terr := parseBrandList(brandsRaw, "userAgentMetadata.brands")
	if terr != nil {
		return nil, terr
	}
	out := &UserAgentMetadata{Brands: brands}
	if fullRaw, present := obj["fullVersionList"]; present {
		full, terr := parseBrandList(fullRaw, "userAgentMetadata.fullVersionList")
		if terr != nil {
			return nil, terr
		}
		out.FullVersionList = full
	}
	platform, ok := obj["platform"].(string)
	if !presentString(obj, "platform") || !ok || !validBoundedText(platform, 1, CDPPlatformMaxLen) {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgentMetadata.platform must be a string of 1..%d characters", CDPPlatformMaxLen))
	}
	out.Platform = platform
	platformVersion, ok := obj["platformVersion"].(string)
	if !presentString(obj, "platformVersion") || !ok || !validBoundedText(platformVersion, 0, CDPPlatformVersionMaxLen) {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgentMetadata.platformVersion must be a string of at most %d characters", CDPPlatformVersionMaxLen))
	}
	out.PlatformVersion = platformVersion
	architecture, ok := obj["architecture"].(string)
	if !presentString(obj, "architecture") || !ok || !validBoundedText(architecture, 0, CDPArchitectureMaxLen) {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgentMetadata.architecture must be a string of at most %d characters", CDPArchitectureMaxLen))
	}
	out.Architecture = architecture
	model, ok := obj["model"].(string)
	if !presentString(obj, "model") || !ok || !validBoundedText(model, 0, CDPModelMaxLen) {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgentMetadata.model must be a string of at most %d characters", CDPModelMaxLen))
	}
	out.Model = model
	mobile, ok := obj["mobile"].(bool)
	if !presentString(obj, "mobile") || !ok {
		return nil, ToolErr("cdp_params_invalid", "userAgentMetadata.mobile must be a boolean")
	}
	out.Mobile = mobile
	if bitnessRaw, present := obj["bitness"]; present {
		bitness, ok := bitnessRaw.(string)
		if !ok || !validBoundedText(bitness, 1, CDPBitnessMaxLen) {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgentMetadata.bitness must be a string of 1..%d characters", CDPBitnessMaxLen))
		}
		out.Bitness = bitness
	}
	if wowRaw, present := obj["wow64"]; present {
		wow, ok := wowRaw.(bool)
		if !ok {
			return nil, ToolErr("cdp_params_invalid", "userAgentMetadata.wow64 must be a boolean")
		}
		out.WoW64 = &wow
	}
	if ffRaw, present := obj["formFactors"]; present {
		arr, ok := ffRaw.([]any)
		if !ok || len(arr) < 1 || len(arr) > CDPMaxFormFactors {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("userAgentMetadata.formFactors must be an array of 1..%d values", CDPMaxFormFactors))
		}
		seen := map[string]bool{}
		out.FormFactors = make([]string, 0, len(arr))
		for _, item := range arr {
			ff, ok := item.(string)
			if !ok || (ff != "Desktop" && ff != "Mobile" && ff != "Tablet") {
				return nil, ToolErr("cdp_params_invalid", "userAgentMetadata.formFactors values must be Desktop, Mobile or Tablet")
			}
			if seen[ff] {
				return nil, ToolErr("cdp_params_invalid", "userAgentMetadata.formFactors must not contain duplicates")
			}
			seen[ff] = true
			out.FormFactors = append(out.FormFactors, ff)
		}
	}
	return out, nil
}

func parseBrandList(raw any, field string) ([]UserAgentBrand, *ToolError) {
	arr, ok := raw.([]any)
	if !ok || len(arr) < 1 || len(arr) > CDPMaxBrands {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("%s must be an array of 1..%d brands", field, CDPMaxBrands))
	}
	out := make([]UserAgentBrand, 0, len(arr))
	for _, item := range arr {
		obj, ok := item.(map[string]any)
		if !ok || obj == nil {
			return nil, ToolErr("cdp_params_invalid", field+" entries must be objects")
		}
		for key := range obj {
			if key != "brand" && key != "version" {
				return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("unexpected param %q for %s entry", key, field))
			}
		}
		brandRaw, brandPresent := obj["brand"]
		versionRaw, versionPresent := obj["version"]
		brand, brandOK := brandRaw.(string)
		version, versionOK := versionRaw.(string)
		if !brandPresent || !brandOK || !validBoundedText(brand, 1, CDPBrandMaxLen) {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("%s brand must be a string of 1..%d characters", field, CDPBrandMaxLen))
		}
		if !versionPresent || !versionOK || !validBoundedText(version, 1, CDPVersionMaxLen) {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("%s version must be a string of 1..%d characters", field, CDPVersionMaxLen))
		}
		out = append(out, UserAgentBrand{Brand: brand, Version: version})
	}
	return out, nil
}

func parseTouchParams(params map[string]any) (*TouchEmulation, *ToolError) {
	enabledRaw, present := params["enabled"]
	enabled, ok := enabledRaw.(bool)
	if !present || !ok {
		return nil, ToolErr("cdp_params_invalid", "enabled must be a boolean")
	}
	maxPoints := 0
	if raw, present := params["maxTouchPoints"]; present {
		v, ok := intValue(raw)
		if !ok || v < CDPTouchMinPoints || v > CDPTouchMaxPoints {
			return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("maxTouchPoints must be an integer in %d..%d", CDPTouchMinPoints, CDPTouchMaxPoints))
		}
		maxPoints = v
	}
	if enabled && maxPoints == 0 {
		return nil, ToolErr("cdp_params_invalid", fmt.Sprintf("maxTouchPoints is required when enabled is true and must be in %d..%d", CDPTouchMinPoints, CDPTouchMaxPoints))
	}
	if !enabled {
		maxPoints = 0
	}
	return &TouchEmulation{Enabled: enabled, MaxTouchPoints: maxPoints}, nil
}

func presentString(obj map[string]any, key string) bool {
	_, ok := obj[key]
	return ok
}

func validBoundedText(s string, min, max int) bool {
	n := len([]rune(s))
	if n < min || n > max {
		return false
	}
	for _, r := range s {
		if r < 0x20 || r == 0x7f {
			return false
		}
	}
	return true
}

func validLanguageList(s string) bool {
	if !validBoundedText(s, 1, CDPLanguageListMaxLen) || strings.ContainsAny(s, ";=") {
		return false
	}
	for _, part := range strings.Split(s, ",") {
		tag := strings.TrimSpace(part)
		if tag == "" {
			return false
		}
		if tag == "*" {
			continue
		}
		if strings.ContainsAny(tag, " \t") {
			return false
		}
		for _, sub := range strings.Split(tag, "-") {
			if len(sub) == 0 || len(sub) > 8 {
				return false
			}
			for _, r := range sub {
				if !((r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9')) {
					return false
				}
			}
		}
	}
	return true
}

// ShouldForwardCDPParams reports whether validated params must be passed to
// the runtime page.cdp() call for method (emulation set/clear methods).
func ShouldForwardCDPParams(method string) bool {
	return cdpWhitelist[method].forwardParams
}

// ValidateCDPResultSize enforces the 256 KiB result limit.
func ValidateCDPResultSize(data []byte) *ToolError {
	if len(data) > CDPMaxResultBytes {
		return ToolErr("cdp_result_too_large", "CDP result exceeds 256 KiB limit")
	}
	return nil
}

func intValue(v any) (int, bool) {
	f, ok := v.(float64)
	if !ok || math.Trunc(f) != f {
		return 0, false
	}
	return int(f), true
}

func trimSpace(s string) string {
	start, end := 0, len(s)
	for start < end && (s[start] == ' ' || s[start] == '\t' || s[start] == '\n' || s[start] == '\r') {
		start++
	}
	for end > start && (s[end-1] == ' ' || s[end-1] == '\t' || s[end-1] == '\n' || s[end-1] == '\r') {
		end--
	}
	return s[start:end]
}

func trimSpaceBytes(b []byte) []byte {
	start, end := 0, len(b)
	for start < end && (b[start] == ' ' || b[start] == '\t' || b[start] == '\n' || b[start] == '\r') {
		start++
	}
	for end > start && (b[end-1] == ' ' || b[end-1] == '\t' || b[end-1] == '\n' || b[end-1] == '\r') {
		end--
	}
	return b[start:end]
}
