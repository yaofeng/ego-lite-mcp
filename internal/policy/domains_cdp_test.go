package policy

import (
	"strings"
	"testing"
)

func TestDomainMatcher(t *testing.T) {
	cases := []struct {
		host     string
		patterns []string
		want     bool
	}{
		{"a.example.com", []string{"*.example.com"}, true},
		{"a.b.example.com", []string{"*.example.com"}, true},
		{"example.com", []string{"*.example.com"}, false},
		{"evil-example.com", []string{"*.example.com"}, false},
		{"A.EXAMPLE.COM", []string{"*.example.com"}, true},
		{"api.example.org", []string{"example.org"}, false},
		{"example.org", []string{"example.org"}, true},
		{"api.example.org", []string{"*.example.org"}, true},
		{"10.0.0.5", []string{"10.0.0.5"}, true},
		{"10.0.0.6", []string{"10.0.0.5"}, false},
		{"anything.test", []string{}, true},
		{"a.例子.测试", []string{"*.例子.测试"}, true},
		{"a.xn--fsqu00a.xn--0zwm56d", []string{"*.例子.测试"}, true},
		{"例子.测试", []string{"*.例子.测试"}, false},
	}
	for _, tc := range cases {
		got, err := MatchHost(tc.host, tc.patterns)
		if err != nil {
			t.Errorf("MatchHost(%q, %v) error: %v", tc.host, tc.patterns, err)
			continue
		}
		if got != tc.want {
			t.Errorf("MatchHost(%q, %v) = %v, want %v", tc.host, tc.patterns, got, tc.want)
		}
	}
}

func TestValidateURL(t *testing.T) {
	allowed := []string{"*.example.com", "example.org", "10.0.0.5", "*.例子.测试"}
	okURLs := []string{
		"https://a.example.com/path?x=1",
		"http://EXAMPLE.ORG:8080/x",
		"http://10.0.0.5:3000/",
		"https://a.例子.测试/页面",
		"https://a.xn--fsqu00a.xn--0zwm56d/",
	}
	for _, raw := range okURLs {
		if host, err := ValidateURL(raw, allowed); err != nil {
			t.Errorf("ValidateURL(%q) rejected: %v (%s)", raw, err, host)
		}
	}
	badURLs := []string{
		"javascript:alert(1)",
		"file:///etc/passwd",
		"data:text/html,<h1>x</h1>",
		"http://user:pass@a.example.com/",
		"https://example.com/",
		"https://evil-example.com/",
		"https://a.example.com.evil.net/",
		"http://",
		"",
	}
	for _, raw := range badURLs {
		_, err := ValidateURL(raw, allowed)
		if err == nil || err.Code != "domain_not_allowed" {
			t.Errorf("ValidateURL(%q) = %v, want domain_not_allowed", raw, err)
		}
	}
	if _, err := ValidateURL("http://10.0.0.6/", allowed); err == nil {
		t.Error("IP outside allowed list accepted")
	}
}

func TestDomainPatternValidation(t *testing.T) {
	for _, good := range []string{"example.com", "*.example.com", "10.0.0.1", "*.例子.测试"} {
		if err := ValidateDomainPattern(good); err != nil {
			t.Errorf("ValidateDomainPattern(%q) = %v", good, err)
		}
	}
	for _, bad := range []string{"", " ", "http://example.com", "example.com/path", "a.*.example.com", "*.*.example.com", "example.com:443", "a b.com"} {
		if err := ValidateDomainPattern(bad); err == nil {
			t.Errorf("ValidateDomainPattern(%q) accepted, want error", bad)
		}
	}
}

func TestCDPWhitelist(t *testing.T) {
	methods := CDPWhitelistMethods()
	want := []string{
		"Browser.getVersion", "CSS.getComputedStyleForNode", "DOM.describeNode",
		"DOM.getBoxModel", "DOM.getDocument", "Emulation.clearDeviceMetricsOverride",
		"Emulation.setDeviceMetricsOverride", "Emulation.setTouchEmulationEnabled",
		"Network.setUserAgentOverride", "Page.getLayoutMetrics",
		"Page.getNavigationHistory", "Performance.getMetrics", "Runtime.getHeapUsage",
	}
	if strings.Join(methods, ",") != strings.Join(want, ",") {
		t.Fatalf("whitelist = %v, want %v", methods, want)
	}
	if IsCDPMethodAllowed("Network.getCookies") {
		t.Fatal("Network.getCookies must not be whitelisted")
	}

	valid := []struct {
		method string
		params string
	}{
		{"Browser.getVersion", `{}`},
		{"Page.getLayoutMetrics", `{}`},
		{"Page.getNavigationHistory", `{}`},
		{"DOM.getDocument", `{}`},
		{"DOM.getDocument", `{"depth":4}`},
		{"DOM.describeNode", `{"selector":"#first"}`},
		{"DOM.describeNode", `{"selector":"#first","depth":10}`},
		{"DOM.getBoxModel", `{"selector":".box"}`},
		{"CSS.getComputedStyleForNode", `{"selector":"#first"}`},
		{"Performance.getMetrics", `{}`},
		{"Runtime.getHeapUsage", `{}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":1280,"height":720,"deviceScaleFactor":1,"mobile":false}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":1,"height":4096,"deviceScaleFactor":0.5,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":4096,"height":1,"deviceScaleFactor":4,"mobile":false}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenWidth":390,"screenHeight":844,"screenOrientation":{"type":"portraitPrimary","angle":0}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":844,"height":390,"deviceScaleFactor":3,"mobile":true,"screenWidth":844,"screenHeight":390,"screenOrientation":{"type":"landscapePrimary","angle":90}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenWidth":430,"screenHeight":932,"screenOrientation":{"type":"portraitSecondary","angle":180}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":844,"height":390,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"landscapeSecondary","angle":270}}`},
		{"Emulation.clearDeviceMetricsOverride", `{}`},
		{"Emulation.clearDeviceMetricsOverride", ``},
		{"Network.setUserAgentOverride", `{"userAgent":"Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1"}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","acceptLanguage":"zh-CN,zh","platform":"iPhone"}`},
		{"Network.setUserAgentOverride", `{"userAgent":""}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","acceptLanguage":"en-US,en","platform":"iPhone","userAgentMetadata":{"brands":[{"brand":"Chromium","version":"158"}],"fullVersionList":[{"brand":"Chromium","version":"158.0.0.0"}],"platform":"iOS","platformVersion":"18.0","architecture":"arm","model":"iPhone","mobile":true,"bitness":"64","wow64":false,"formFactors":["Mobile"]}}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":true,"maxTouchPoints":5}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":false}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":false,"maxTouchPoints":1}`},
	}
	for _, tc := range valid {
		if _, err := ValidateCDP(tc.method, []byte(tc.params)); err != nil {
			t.Errorf("ValidateCDP(%s, %s) rejected: %v", tc.method, tc.params, err)
		}
	}

	negativeMethods := []string{
		"Runtime.evaluate", "Runtime.callFunctionOn", "Page.navigate", "Page.reload",
		"Page.captureScreenshot", "Network.getAllCookies", "Network.getCookies",
		"Network.setCookie", "Network.deleteCookies", "Network.clearBrowserCookies",
		"Fetch.enable", "Target.getTargets", "Target.createTarget", "Browser.close",
		"Debugger.enable", "Input.dispatchMouseEvent", "Input.dispatchTouchEvent",
		"Network.setExtraHTTPHeaders", "Network.setUserAgentOverride ", "Network.setUserAgentOverride\n",
		"Emulation.setUserAgentOverride", "Emulation.setEmitTouchEventsForMouse",
		"Emulation.setEmulatedMedia", "Emulation.resetPageScaleFactor",
		"emulation.setDeviceMetricsOverride", "Emulation.setDeviceMetricsOverride ",
		"Emulation.clearDeviceMetricsOverride\n",
		"Storage.getCookies", "DOM.setAttributeValue", "DOM.removeNode", "CSS.setStyleTexts",
		"dom.describeNode", " Dom.describeNode", "Dom.describeNode", "DOM.describeNode ",
		"DOM.describeNode\n", "",
	}
	for _, m := range negativeMethods {
		if _, err := ValidateCDP(m, []byte(`{"selector":"#a"}`)); err == nil || err.Code != "cdp_command_not_allowed" {
			t.Errorf("ValidateCDP(%q) = %v, want cdp_command_not_allowed", m, err)
		}
	}

	invalidParams := []struct {
		method string
		params string
	}{
		{"Browser.getVersion", `{"foo":1}`},
		{"Page.getLayoutMetrics", `[]`},
		{"DOM.getDocument", `{"pierce":true}`},
		{"DOM.getDocument", `{"pierce":false}`},
		{"DOM.getDocument", `{"depth":11}`},
		{"DOM.getDocument", `{"depth":-1}`},
		{"DOM.describeNode", `{}`},
		{"DOM.describeNode", `{"nodeId":1}`},
		{"DOM.describeNode", `{"selector":"#a","nodeId":1}`},
		{"DOM.describeNode", `{"selector":""}`},
		{"DOM.describeNode", `{"selector":"#a","depth":11}`},
		{"DOM.getBoxModel", `{"nodeId":1}`},
		{"CSS.getComputedStyleForNode", `{}`},
		{"CSS.getComputedStyleForNode", `{"selector":"#a","extra":true}`},
		{"Runtime.getHeapUsage", `{"x":1}`},
		{"Emulation.setDeviceMetricsOverride", `{}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3}`},
		{"Emulation.setDeviceMetricsOverride", `{"height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":0,"height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":-1,"height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":4097,"height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390.5,"height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":"390","height":844,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":0,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":-1,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":4097,"deviceScaleFactor":3,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":0,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":-1,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":4.1,"mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":"3","mobile":true}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":"true"}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":1}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenWidth":390}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenHeight":844}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenWidth":0,"screenHeight":844}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenWidth":390,"screenHeight":4097}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"landscapePrimary","angle":90}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":844,"height":390,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"portraitPrimary","angle":0}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"portraitPrimary","angle":90}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"portraitPrimary"}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"portraitPrimary","angle":0,"extra":1}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenOrientation":{"type":"bogus","angle":0}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"screenWidth":844,"screenHeight":390,"screenOrientation":{"type":"portraitPrimary","angle":0}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"viewport":{"x":0,"y":0,"width":390,"height":844,"scale":1}}`},
		{"Emulation.setDeviceMetricsOverride", `{"width":390,"height":844,"deviceScaleFactor":3,"mobile":true,"selector":"#a"}`},
		{"Emulation.setDeviceMetricsOverride", `[]`},
		{"Emulation.clearDeviceMetricsOverride", `{"foo":1}`},
		{"Emulation.clearDeviceMetricsOverride", `{"width":390}`},
		{"Emulation.clearDeviceMetricsOverride", `[]`},
		{"Network.setUserAgentOverride", `{}`},
		{"Network.setUserAgentOverride", `{"userAgent":1}`},
		{"Network.setUserAgentOverride", `{"userAgent":"","acceptLanguage":"zh-CN"}`},
		{"Network.setUserAgentOverride", `{"userAgent":"","userAgentMetadata":{"brands":[{"brand":"A","version":"1"}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":true}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"` + strings.Repeat("a", CDPUserAgentMaxLen+1) + `"}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","acceptLanguage":"zh-CN,zh;q=0.9"}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","acceptLanguage":""}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","platform":1}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","platform":""}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","extra":true}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":null}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":[]}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[{"brand":"Chromium","version":"158"}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone"}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":true}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[{"brand":"Chromium"}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":true}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[{"brand":"Chromium","version":"158","extra":1}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":true}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[{"brand":"Chromium","version":"158"}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":"true"}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[{"brand":"Chromium","version":"158"}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":true,"formFactors":["Watch"]}}`},
		{"Network.setUserAgentOverride", `{"userAgent":"MobileUA","userAgentMetadata":{"brands":[{"brand":"Chromium","version":"158"}],"platform":"iOS","platformVersion":"18","architecture":"arm","model":"iPhone","mobile":true,"unknown":1}}`},
		{"Emulation.setTouchEmulationEnabled", `{}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":"true","maxTouchPoints":5}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":true}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":true,"maxTouchPoints":0}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":true,"maxTouchPoints":11}`},
		{"Emulation.setTouchEmulationEnabled", `{"enabled":true,"maxTouchPoints":5,"extra":1}`},
	}
	for _, tc := range invalidParams {
		if _, err := ValidateCDP(tc.method, []byte(tc.params)); err == nil || err.Code != "cdp_params_invalid" {
			t.Errorf("ValidateCDP(%s, %s) = %v, want cdp_params_invalid", tc.method, tc.params, err)
		}
	}

	big := `{"selector":"` + strings.Repeat("a", CDPMaxParamsBytes+10) + `"}`
	if _, err := ValidateCDP("DOM.getBoxModel", []byte(big)); err == nil || err.Code != "cdp_params_invalid" {
		t.Errorf("oversized params = %v, want cdp_params_invalid", err)
	}
	if err := ValidateCDPResultSize(make([]byte, CDPMaxResultBytes)); err != nil {
		t.Errorf("exact 256 KiB result rejected: %v", err)
	}
	if err := ValidateCDPResultSize(make([]byte, CDPMaxResultBytes+1)); err == nil || err.Code != "cdp_result_too_large" {
		t.Errorf("oversized result = %v, want cdp_result_too_large", err)
	}
}
