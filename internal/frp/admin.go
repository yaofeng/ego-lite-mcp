package frp

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

// adminClient talks to the embedded frps dashboard API bound to loopback with
// random basic-auth credentials.
type adminClient struct {
	baseURL string
	user    string
	pass    string
	hc      *http.Client
}

func newAdminClient(port int, user, pass string) *adminClient {
	return &adminClient{
		baseURL: "http://" + net.JoinHostPort("127.0.0.1", strconv.Itoa(port)),
		user:    user,
		pass:    pass,
		hc:      &http.Client{Timeout: 2 * time.Second},
	}
}

type v2Envelope[T any] struct {
	Code int    `json:"code"`
	Msg  string `json:"msg"`
	Data T      `json:"data"`
}

type v2Page[T any] struct {
	Total    int `json:"total"`
	Page     int `json:"page"`
	PageSize int `json:"pageSize"`
	Items    []T `json:"items"`
}

type adminSystemInfo struct {
	Version string `json:"version"`
	Config  struct {
		BindPort       int    `json:"bindPort"`
		VhostHTTPPort  int    `json:"vhostHTTPPort"`
		VhostHTTPSPort int    `json:"vhostHTTPSPort"`
		AllowPortsStr  string `json:"allowPortsStr"`
		TLSForce       bool   `json:"tlsForce"`
	} `json:"config"`
	Status struct {
		ClientCounts    int64            `json:"clientCounts"`
		ProxyTypeCounts map[string]int64 `json:"proxyTypeCounts"`
	} `json:"status"`
}

type adminClientItem struct {
	Key              string `json:"key"`
	User             string `json:"user"`
	ClientID         string `json:"clientID"`
	RunID            string `json:"runID"`
	Version          string `json:"version"`
	WireProtocol     string `json:"wireProtocol"`
	Hostname         string `json:"hostname"`
	ClientIP         string `json:"clientIP"`
	FirstConnectedAt int64  `json:"firstConnectedAt"`
	LastConnectedAt  int64  `json:"lastConnectedAt"`
	DisconnectedAt   int64  `json:"disconnectedAt"`
	Online           bool   `json:"online"`
}

type adminProxyItem struct {
	Name     string `json:"name"`
	User     string `json:"user"`
	ClientID string `json:"clientID"`
	Spec     struct {
		Type  string                `json:"type"`
		TCP   *adminRemotePortSpec  `json:"tcp"`
		UDP   *adminRemotePortSpec  `json:"udp"`
		HTTP  *adminDomainProxySpec `json:"http"`
		HTTPS *adminDomainProxySpec `json:"https"`
		Mux   *adminDomainProxySpec `json:"tcpmux"`
	} `json:"spec"`
	Status struct {
		State           string `json:"phase"`
		CurConns        int64  `json:"curConns"`
		LastStartAt     int64  `json:"lastStartAt"`
		LastCloseAt     int64  `json:"lastCloseAt"`
		TodayTrafficIn  int64  `json:"todayTrafficIn"`
		TodayTrafficOut int64  `json:"todayTrafficOut"`
	} `json:"status"`
}

type adminRemotePortSpec struct {
	RemotePort *int `json:"remotePort"`
}

type adminDomainProxySpec struct {
	CustomDomains []string `json:"customDomains"`
	Subdomain     string   `json:"subdomain"`
}

func (c *adminClient) getJSON(path string, out any) error {
	req, err := http.NewRequest(http.MethodGet, c.baseURL+path, nil)
	if err != nil {
		return err
	}
	req.SetBasicAuth(c.user, c.pass)
	resp, err := c.hc.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	body, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil {
		return err
	}
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("admin api %s returned HTTP %d", path, resp.StatusCode)
	}
	if err := json.Unmarshal(body, out); err != nil {
		return fmt.Errorf("admin api %s returned invalid JSON: %w", path, err)
	}
	return nil
}

func (c *adminClient) systemInfo() (*adminSystemInfo, error) {
	var env v2Envelope[adminSystemInfo]
	if err := c.getJSON("/api/v2/system/info", &env); err != nil {
		return nil, err
	}
	if env.Code != 0 && env.Code != http.StatusOK {
		return nil, fmt.Errorf("admin api system info error %d: %s", env.Code, env.Msg)
	}
	return &env.Data, nil
}

func (c *adminClient) listClients() ([]adminClientItem, error) {
	var all []adminClientItem
	for page := 1; page <= 20; page++ {
		var env v2Envelope[v2Page[adminClientItem]]
		if err := c.getJSON(fmt.Sprintf("/api/v2/clients?page=%d&pageSize=200", page), &env); err != nil {
			return nil, err
		}
		if env.Code != 0 && env.Code != http.StatusOK {
			return nil, fmt.Errorf("admin api clients error %d: %s", env.Code, env.Msg)
		}
		all = append(all, env.Data.Items...)
		if len(env.Data.Items) < env.Data.PageSize || len(all) >= env.Data.Total {
			break
		}
	}
	return all, nil
}

func (c *adminClient) listProxies() ([]adminProxyItem, error) {
	var all []adminProxyItem
	for page := 1; page <= 20; page++ {
		var env v2Envelope[v2Page[adminProxyItem]]
		if err := c.getJSON(fmt.Sprintf("/api/v2/proxies?page=%d&pageSize=200", page), &env); err != nil {
			return nil, err
		}
		if env.Code != 0 && env.Code != http.StatusOK {
			return nil, fmt.Errorf("admin api proxies error %d: %s", env.Code, env.Msg)
		}
		all = append(all, env.Data.Items...)
		if len(env.Data.Items) < env.Data.PageSize || len(all) >= env.Data.Total {
			break
		}
	}
	return all, nil
}

// adminBasePath is used by tests to assert paths are properly escaped.
func adminProxyPath(name string) string {
	return "/api/v2/proxies/" + url.PathEscape(name)
}

// sanitizeAdminError strips credentials/URLs from admin errors before surfacing.
func sanitizeAdminError(err error) string {
	if err == nil {
		return ""
	}
	msg := err.Error()
	msg = strings.ReplaceAll(msg, "\n", " ")
	if len([]rune(msg)) > 200 {
		msg = string([]rune(msg)[:200])
	}
	return msg
}
