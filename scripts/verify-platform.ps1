# Task 21 platform acceptance script — Windows 11 x64
#
# Verifies an unsigned internal EgoLite MCP Windows package (zip or directory):
#   STATIC:  package files, build-info.txt, PE machine architecture consistency
#            (x86_64), SHA-256 against sibling SHA256SUMS-windows.txt when present.
#   RUNTIME: scripts/smoke-sidecar.ps1 on a relocated install copy
#            (EgoLiteMCP.exe --print-resolution + egosmoke.exe);
#            MCP core flow via IPC + Streamable HTTP (doctor, 19 core tools,
#            session/navigate/snapshot/click/wait_for/fill/extract/screenshot/
#            handoff/blocked/resume_request/not-auto-approved/explicit IPC
#            approve/fresh snapshot/close); real ego-browser Space before/after;
#            timeout + sessions.cancel process-tree cleanup; upload path rules
#            (case / UNC / device / drive-relative / root-relative / relative /
#            NUL / outside root; reserved download names via Go unit test when
#            Go is available); loopback default + non-loopback rejection
#            (firewall prompt itself is a manual checklist item);
#            native single-instance + process lifecycle for EgoLiteMCP.exe.
#            Window/tray visuals are printed as a MANUAL checklist.
#
# Foreign arch / non-Windows host: static validation only, runtime PENDING
# (exit 0 unless -RequireRun).
#
# Usage (PowerShell on Windows 11 x64):
#   pwsh -File scripts\verify-platform.ps1 `
#     -Package dist\ego-lite-mcp-0.1.0-internal.2-windows-amd64.zip `
#     -EgoBrowser C:\path\to\ego-browser.exe `
#     -ExpectVersion 0.1.0-internal.2 -ExpectCommit 75b0a04
#   -StaticOnly : static checks only (works on any host with PowerShell)
param(
    [string]$Package = "",
    [string]$EgoBrowser = "",
    [string]$ExpectedArch = "x86_64",
    [string]$Profile = "Default",
    [string]$ExpectVersion = "",
    [string]$ExpectCommit = "",
    [string]$ReportPath = "",
    [switch]$StaticOnly,
    [switch]$RequireRun,
    [switch]$AllowFakeEgo,
    [switch]$SkipCore,
    [switch]$SkipGui,
    [switch]$Keep
)
if ($PSVersionTable.PSVersion.Major -lt 7) {
    Write-Host "verify-platform.ps1 requires PowerShell 7 or newer (pwsh). Windows PowerShell 5.1 is not supported."
    exit 2
}
$ErrorActionPreference = "Stop"

$script:Root = Split-Path -Parent $PSScriptRoot
$script:Pass = 0
$script:Fail = 0
$script:Skip = 0
$script:Manual = 0
$script:ReportWriter = $null

function Log([string]$msg) {
    Write-Host $msg
    if ($null -ne $script:ReportWriter) { $script:ReportWriter.WriteLine($msg) }
}
function Pass([string]$name, [string]$detail = "") {
    $script:Pass++
    if ($detail) { Log "PASS  $name $detail" } else { Log "PASS  $name" }
}
function Fail([string]$name, [string]$detail = "") {
    $script:Fail++
    if ($detail) { Log "FAIL  $name $detail" } else { Log "FAIL  $name" }
}
function Skip([string]$name, [string]$detail = "") {
    $script:Skip++
    if ($detail) { Log "SKIP  $name ($detail)" } else { Log "SKIP  $name" }
}
function Manual([string]$name, [string]$detail = "") {
    $script:Manual++
    Log "MANUAL $name $detail"
}
function Normalize-Arch([string]$a) {
    switch ("$a".Trim().ToLowerInvariant()) {
        "x86_64" { return "x86_64" }
        "x86-64" { return "x86_64" }
        "amd64"  { return "x86_64" }
        "arm64"  { return "arm64" }
        "aarch64" { return "arm64" }
        default  { return "unknown" }
    }
}
function Get-PEBinaryArch([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "missing" }
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            if ($fs.Length -lt 64) { return "unknown" }
            $br = [System.IO.BinaryReader]::new($fs)
            if ($br.ReadUInt16() -ne 0x5A4D) { return "unknown" }
            $fs.Position = 0x3C
            $peOffset = $br.ReadInt32()
            if ($peOffset -lt 0 -or ($peOffset + 6) -gt $fs.Length) { return "unknown" }
            $fs.Position = $peOffset
            if ($br.ReadUInt32() -ne 0x00004550) { return "unknown" }
            $machine = $br.ReadUInt16()
            if ($machine -eq 0x8664) { return "x86_64" }
            if ($machine -eq 0xAA64) { return "arm64" }
            return "unknown"
        } finally { $fs.Close() }
    } catch { return "unknown" }
}
function Get-FreePort {
    $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $l.Start()
    $port = ([System.Net.IPEndPoint]$l.LocalEndpoint).Port
    $l.Stop()
    return $port
}

function Get-PESubsystem([string]$Path) {
    # IMAGE_OPTIONAL_HEADER.Subsystem offset is the same for PE32 and PE32+:
    # PE signature (4) + COFF header (20) + optional header offset 68.
    try {
        if (-not (Test-Path -LiteralPath $Path)) { return 0 }
        $bytes = [System.IO.File]::ReadAllBytes($Path)
        if ($bytes.Length -lt 0x40) { return 0 }
        $pe = [System.BitConverter]::ToInt32($bytes, 0x3C)
        if ($pe -lt 0 -or ($pe + 24 + 70) -gt $bytes.Length) { return 0 }
        if ([System.BitConverter]::ToUInt32($bytes, $pe) -ne 0x00004550) { return 0 }
        return [int][System.BitConverter]::ToUInt16($bytes, $pe + 24 + 68)
    } catch { return 0 }
}

function Remove-CaseDuplicateEnvironmentNames {
    # Windows PowerShell 5.1's Start-Process / ProcessStartInfo.EnvironmentVariables
    # throws "Item has already been added" when the environment block contains
    # names differing only by case (e.g. NO_PROXY and no_proxy). Keep one of
    # each case-insensitive group before any child process is started.
    try {
        $seen = @{}
        foreach ($name in @([System.Environment]::GetEnvironmentVariables().Keys)) {
            $lower = ([string]$name).ToLowerInvariant()
            if ($seen.ContainsKey($lower)) {
                try { [System.Environment]::SetEnvironmentVariable([string]$name, $null, 'Process') } catch { }
            } else {
                $seen[$lower] = $name
            }
        }
    } catch { }
}
function Get-Sha256([string]$Path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}
function ConvertTo-JsonCompact($obj) {
    return ($obj | ConvertTo-Json -Compress -Depth 12)
}

# ---- C# helpers: loopback test page + MCP HTTP client --------------------
$cs = @'
#pragma warning disable 618
using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;

namespace EgoPlatform {
    public class Resp { public int Status; public string Body; }
    public class Pending { public HttpWebRequest Request; public IAsyncResult Result; }

    public class LoopbackServer : IDisposable {
        private TcpListener listener;
        private volatile bool running = true;
        private Thread thread;
        public int Port;
        private string nonce;

        public LoopbackServer(string nonce) {
            this.nonce = nonce;
            listener = new TcpListener(IPAddress.Loopback, 0);
            listener.Start();
            Port = ((IPEndPoint)listener.LocalEndpoint).Port;
            thread = new Thread(AcceptLoop);
            thread.IsBackground = true;
            thread.Start();
        }
        public string Url(string path) { return "http://127.0.0.1:" + Port + path; }
        private void AcceptLoop() {
            while (running) {
                try {
                    TcpClient c = listener.AcceptTcpClient();
                    ThreadPool.QueueUserWorkItem(delegate(object o) { Handle((TcpClient)o); }, c);
                } catch (Exception) { if (!running) break; }
            }
        }
        private void Handle(TcpClient c) {
            try {
                using (c) {
                    c.ReceiveTimeout = 5000; c.SendTimeout = 5000;
                    using (NetworkStream s = c.GetStream()) {
                        MemoryStream ms = new MemoryStream();
                        byte[] buf = new byte[4096];
                        int headerEnd = -1;
                        while (headerEnd < 0) {
                            int n = s.Read(buf, 0, buf.Length);
                            if (n <= 0) return;
                            ms.Write(buf, 0, n);
                            byte[] all = ms.ToArray();
                            for (int i = 0; i + 3 < all.Length; i++) {
                                if (all[i] == 13 && all[i + 1] == 10 && all[i + 2] == 13 && all[i + 3] == 10) { headerEnd = i; break; }
                            }
                            if (ms.Length > 65536) return;
                        }
                        byte[] raw = ms.ToArray();
                        string head = Encoding.ASCII.GetString(raw, 0, headerEnd);
                        string first = head.Split('\n')[0].Trim();
                        string[] parts = first.Split(' ');
                        string path = parts.Length > 1 ? parts[1] : "/";
                        string body;
                        string status = "200 OK";
                        int q = path.IndexOf('?');
                        if (q >= 0) path = path.Substring(0, q);
                        if (path.StartsWith("/page/")) {
                            body = BuildPage(path.Substring("/page/".Length));
                        } else if (path == "/favicon.ico") {
                            status = "404 Not Found"; body = "";
                        } else {
                            status = "404 Not Found"; body = "not found";
                        }
                        byte[] bodyBytes = Encoding.UTF8.GetBytes(body);
                        string respHead = "HTTP/1.1 " + status + "\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: " + bodyBytes.Length + "\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
                        byte[] headBytes = Encoding.ASCII.GetBytes(respHead);
                        s.Write(headBytes, 0, headBytes.Length);
                        if (bodyBytes.Length > 0) s.Write(bodyBytes, 0, bodyBytes.Length);
                        s.Flush();
                    }
                }
            } catch (Exception) { }
        }
        private string Marker(string name) {
            using (var sha = System.Security.Cryptography.SHA256.Create()) {
                byte[] h = sha.ComputeHash(Encoding.UTF8.GetBytes(name));
                string hex = BitConverter.ToString(h).Replace("-", "").ToLowerInvariant().Substring(0, 8);
                return "EGO-" + nonce + "-" + name + "-" + hex;
            }
        }
        private string BuildPage(string name) {
            string marker = Marker(name);
            string html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>EgoTest __NAME__</title></head>" +
                "<body><h1 id=\"marker\">__MARKER__</h1>" +
                "<p id=\"intro\">Unique marker for __NAME__: __MARKER__</p>" +
                "<button id=\"start-btn\" type=\"button\">Run test</button>" +
                "<p>status: <span id=\"status\">idle</span></p>" +
                "<p>count: <span id=\"count\">0</span></p>" +
                "<p>async: <span id=\"async\"></span></p>" +
                "<form id=\"name-form\"><label for=\"name-input\">Name</label>" +
                "<input id=\"name-input\" name=\"name\" type=\"text\" autocomplete=\"off\">" +
                "<input id=\"file-input\" name=\"file\" type=\"file\">" +
                "<button id=\"submit-btn\" type=\"submit\">Submit</button></form>" +
                "<p id=\"greeting\"></p>" +
                "<script>(function(){" +
                "var count=0;" +
                "document.getElementById('start-btn').addEventListener('click', function(){" +
                "document.getElementById('status').textContent='clicked';" +
                "setTimeout(function(){ count+=1; document.getElementById('count').textContent=String(count);" +
                "document.getElementById('async').textContent='\\u7b2c '+count+' \\u6b21\\u70b9\\u51fb'; }, 250);" +
                "});" +
                "document.getElementById('name-form').addEventListener('submit', function(ev){" +
                "ev.preventDefault();" +
                "var v=document.getElementById('name-input').value.trim();" +
                "document.getElementById('greeting').textContent='\\u4f60\\u597d\\uff0c'+v;" +
                "});" +
                "})();</script></body></html>";
            return html.Replace("__NAME__", name).Replace("__MARKER__", marker);
        }
        public void Dispose() {
            running = false;
            try { listener.Stop(); } catch (Exception) { }
        }
    }

    public static class PlatformHttp {
        private static string Escape(string s) {
            if (s == null) return "";
            return s.Replace("\\", "\\\\").Replace("\"", "\\\"");
        }
        private static string Meta() {
            return "\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",\"io.modelcontextprotocol/clientCapabilities\":{}}";
        }
        private static string ToolsListBody() {
            return "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{" + Meta() + "}}";
        }
        private static string ToolBody(string tool, string argsJson) {
            if (string.IsNullOrEmpty(argsJson)) argsJson = "{}";
            return "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"" + Escape(tool) + "\",\"arguments\":" + argsJson + "," + Meta() + "}}";
        }
        private static HttpWebRequest Build(string url, string token, string method, string tool, string body) {
            HttpWebRequest req = (HttpWebRequest)WebRequest.Create(url);
            req.Method = "POST";
            req.ContentType = "application/json";
            req.Accept = "application/json, text/event-stream";
            req.Timeout = 90000; req.ReadWriteTimeout = 90000;
            req.Headers["Authorization"] = "Bearer " + token;
            req.Headers["MCP-Protocol-Version"] = "2026-07-28";
            req.Headers["Mcp-Method"] = method;
            if (!string.IsNullOrEmpty(tool)) req.Headers["Mcp-Name"] = tool;
            byte[] data = Encoding.UTF8.GetBytes(body);
            req.ContentLength = data.Length;
            using (Stream s = req.GetRequestStream()) { s.Write(data, 0, data.Length); }
            return req;
        }
        private static Resp ReadResp(WebResponse resp) {
            HttpWebResponse hr = (HttpWebResponse)resp;
            using (Stream s = resp.GetResponseStream())
            using (StreamReader sr = new StreamReader(s, Encoding.UTF8)) {
                string raw = sr.ReadToEnd();
                string ctype = resp.ContentType ?? "";
                if (ctype.IndexOf("text/event-stream", StringComparison.OrdinalIgnoreCase) >= 0) {
                    string[] lines = raw.Replace("\r", "").Split('\n');
                    foreach (string line in lines) {
                        if (line.StartsWith("data:")) {
                            string payload = line.Substring(5).Trim();
                            if (payload.Length > 0) { raw = payload; break; }
                        }
                    }
                }
                return new Resp { Status = (int)hr.StatusCode, Body = raw };
            }
        }
        private static Resp Read(HttpWebRequest req) {
            try { using (WebResponse resp = req.GetResponse()) return ReadResp(resp); }
            catch (WebException we) {
                if (we.Response != null) { try { return ReadResp(we.Response); } catch (Exception) { } }
                return new Resp { Status = 0, Body = "{\"error\":{\"code\":\"network_error\",\"message\":\"" + Escape(we.Message) + "\"}}" };
            }
        }
        public static Resp ToolsList(string url, string token) {
            return Read(Build(url, token, "tools/list", "", ToolsListBody()));
        }
        public static Resp Tool(string url, string token, string tool, string argsJson) {
            return Read(Build(url, token, "tools/call", tool, ToolBody(tool, argsJson)));
        }
        public static Pending StartTool(string url, string token, string tool, string argsJson) {
            HttpWebRequest req = Build(url, token, "tools/call", tool, ToolBody(tool, argsJson));
            Pending p = new Pending();
            p.Request = req;
            p.Result = req.BeginGetResponse(null, null);
            return p;
        }
        public static Resp EndPending(Pending p) {
            try { return ReadResp(p.Request.EndGetResponse(p.Result)); }
            catch (WebException we) {
                if (we.Response != null) { try { return ReadResp(we.Response); } catch (Exception) { } }
                return new Resp { Status = 0, Body = "{\"error\":{\"code\":\"network_error\"}}" };
            } catch (Exception e) {
                return new Resp { Status = 0, Body = "{\"error\":{\"code\":\"error\",\"message\":\"" + Escape(e.Message) + "\"}}" };
            }
        }
    }
}
'@

# ---- IPC / MCP helpers ----------------------------------------------------
$script:IpcId = 0
$script:Sidecar = $null
$script:SidecarPort = 0
$script:SidecarUrl = ""

function Invoke-Ipc([string]$Method, $Params) {
    if ($null -eq $Params) { $Params = @{} }
    $script:IpcId++
    $id = $script:IpcId
    $frame = ConvertTo-JsonCompact @{ v = 1; id = $id; method = $Method; params = $Params }
    try {
        $script:Sidecar.StandardInput.WriteLine($frame)
        $script:Sidecar.StandardInput.Flush()
    } catch {
        return [pscustomobject]@{ Ok = $false; Result = $null; Code = "ipc_write_failed"; Message = "$($_.Exception.Message)" }
    }
    while ($true) {
        $line = $script:Sidecar.StandardOutput.ReadLine()
        if ($null -eq $line) {
            return [pscustomobject]@{ Ok = $false; Result = $null; Code = "sidecar_exited"; Message = "sidecar stdout closed during $Method" }
        }
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $msg = $null
        try { $msg = $line | ConvertFrom-Json } catch { continue }
        if ($null -eq $msg) { continue }
        if ($null -eq $msg.id) { continue }
        if ([int]$msg.id -ne $id) { continue }
        if ($msg.ok -eq $true) {
            return [pscustomobject]@{ Ok = $true; Result = $msg.result; Code = ""; Message = "" }
        }
        $code = "ipc_error"; $m = ""
        if ($msg.error) { $code = "$($msg.error.code)"; $m = "$($msg.error.message)" }
        return [pscustomobject]@{ Ok = $false; Result = $null; Code = $code; Message = $m }
    }
}

function Start-Sidecar([string]$EgoPath, [string]$DataDir, [string]$TmpDir) {
    $port = Get-FreePort
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $script:SidecarExe
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $false
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables["EGOMCP_DATA_DIR"] = $DataDir
    $psi.EnvironmentVariables["EGOMCP_LISTEN_ADDR"] = "127.0.0.1:$port"
    $psi.EnvironmentVariables["EGOMCP_EGO_BROWSER_PATH"] = $EgoPath
    $psi.EnvironmentVariables["TMPDIR"] = $TmpDir
    $psi.EnvironmentVariables["TEMP"] = $TmpDir
    $psi.EnvironmentVariables["TMP"] = $TmpDir
    $p = [System.Diagnostics.Process]::Start($psi)
    $script:Sidecar = $p
    $script:SidecarPort = $port
    $script:SidecarUrl = "http://127.0.0.1:$port/mcp"
    $deadline = (Get-Date).AddSeconds(15)
    $last = $null
    while ((Get-Date) -lt $deadline) {
        if ($p.HasExited) { throw "sidecar exited early rc=$($p.ExitCode)" }
        $r = Invoke-Ipc "system.status" @{}
        $last = $r
        if ($r.Ok) { return $r.Result }
        Start-Sleep -Milliseconds 100
    }
    throw "sidecar not ready: $($last.Code) $($last.Message)"
}

function Stop-Sidecar {
    if ($null -eq $script:Sidecar) { return }
    try { [void](Invoke-Ipc "system.shutdown" @{}) } catch { }
    try {
        if (-not $script:Sidecar.WaitForExit(5000)) { $script:Sidecar.Kill() }
    } catch { }
    $script:Sidecar = $null
}

function Convert-ToolResponse($resp) {
    $parsed = $null
    if ($resp.Body) { try { $parsed = $resp.Body | ConvertFrom-Json } catch { $parsed = $null } }
    $isErr = ($resp.Status -ne 200)
    $sc = $null; $err = $null
    if ($null -ne $parsed) {
        if ($parsed.result) {
            $sc = $parsed.result.structuredContent
            if ($parsed.result.isError -eq $true) { $isErr = $true }
        } else { $isErr = $true }
        if ($isErr) {
            if ($sc -and $sc.error_code) { $err = "$($sc.error_code)" }
            elseif ($parsed.error -and $parsed.error.code) { $err = "$($parsed.error.code)" }
            elseif ($parsed.result -and $parsed.result.content -and @($parsed.result.content).Count -gt 0) { $err = "$($parsed.result.content[0].text)" }
            else { $err = "http_$($resp.Status)" }
        }
    } else { $isErr = $true; $err = "http_$($resp.Status)" }
    return [pscustomobject]@{ IsError = $isErr; Error = $err; SC = $sc; Status = $resp.Status; Parsed = $parsed }
}

function Invoke-Tool([string]$Token, [string]$Name, $Arguments) {
    if ($null -eq $Arguments) { $Arguments = @{} }
    $argsJson = ConvertTo-JsonCompact $Arguments
    $resp = [EgoPlatform.PlatformHttp]::Tool($script:SidecarUrl, $Token, $Name, $argsJson)
    return Convert-ToolResponse $resp
}

function Test-FakeEgo([string]$Path) {
    return ((Split-Path -Leaf $Path).ToLowerInvariant() -like "*fakeego*")
}

function Invoke-ProcessCapture([string]$FileName, [string]$Arguments, [string]$StdinText = "") {
    # Capture raw stdout/stderr without PowerShell's native-stderr error-record
    # wrapping (which differs between Windows PowerShell 5.1 and 7).
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FileName
    $psi.Arguments = $Arguments
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $psi.StandardOutputEncoding = $utf8
    $psi.StandardErrorEncoding = $utf8
    $p = [System.Diagnostics.Process]::Start($psi)
    $errTask = $p.StandardError.ReadToEndAsync()
    if ($StdinText) { $p.StandardInput.Write($StdinText) }
    $p.StandardInput.Close()
    $stdout = $p.StandardOutput.ReadToEnd()
    $stderr = $errTask.Result
    $p.WaitForExit()
    return [pscustomobject]@{ Out = $stdout; Err = $stderr; ExitCode = $p.ExitCode }
}

function Get-EgoSpaces([string]$EgoPath) {
    $js = "const spaces = await listTaskSpaces();`nconst mine = spaces.filter((s) => s.name && s.name.startsWith('egomcp-sess_'));`nconsole.log(JSON.stringify({count: spaces.length, own_count: mine.length}));`n"
    # ego-browser writes the JSON result to stderr; capture both streams raw.
    $captured = Invoke-ProcessCapture $EgoPath "nodejs" $js
    $out = $captured.Out + "`n" + $captured.Err
    foreach ($line in ($out -split "`r?`n")) {
        $t = $line.Trim()
        if ($t.StartsWith("{") -and $t.Contains("own_count")) {
            try {
                $d = $t | ConvertFrom-Json
                $u = [int]$d.count - [int]$d.own_count
                return [pscustomobject]@{ Count = [int]$d.count; OwnCount = [int]$d.own_count; UserCount = $u }
            } catch { }
        }
    }
    return [pscustomobject]@{ Error = "list_spaces_failed"; Raw = $out.Substring(0, [Math]::Min(300, $out.Length)) }
}

function Set-ChildEnv([hashtable]$Values) {
    $saved = @{}
    foreach ($k in $Values.Keys) {
        $saved[$k] = [Environment]::GetEnvironmentVariable($k, "Process")
        [Environment]::SetEnvironmentVariable($k, $Values[$k], "Process")
    }
    return $saved
}
function Restore-ChildEnv([hashtable]$Saved) {
    foreach ($k in $Saved.Keys) {
        [Environment]::SetEnvironmentVariable($k, $Saved[$k], "Process")
    }
}

# ---- Main -----------------------------------------------------------------
$reportFull = $ReportPath
if (-not $reportFull) { $reportFull = Join-Path $script:Root "build\verify-platform\windows-report.txt" }
$reportDir = Split-Path -Parent $reportFull
if ($reportDir -and -not (Test-Path $reportDir)) { New-Item -ItemType Directory -Path $reportDir -Force | Out-Null }
$script:ReportWriter = [System.IO.StreamWriter]::new($reportFull, $false, [System.Text.UTF8Encoding]::new($false))
$script:ReportWriter.AutoFlush = $true
$workDir = Join-Path ([System.IO.Path]::GetTempPath()) ("egomcp-win-verify-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $workDir -Force | Out-Null
$script:GuiProcess = $null
$script:GuiSidecarPid = 0

try {
    Remove-CaseDuplicateEnvironmentNames
    $addTypeParams = @{ TypeDefinition = $cs; Language = "CSharp" }
    if ($PSVersionTable.PSVersion.Major -ge 7) {
        # .NET's modern C# compiler reports WebRequest.Create as obsolete
        # (SYSLIB0014), while Windows PowerShell 5.1's older compiler rejects
        # that warning number as invalid. Keep the numeric 618 pragma in the
        # source for 5.1 and pass the modern warning id only on PowerShell 7.
        $addTypeParams["CompilerOptions"] = "/nowarn:SYSLIB0014"
    }
    Add-Type @addTypeParams

    $HostIsWindows = ($env:OS -eq "Windows_NT")
    $HostArch = "unknown"
    if ($HostIsWindows) {
        $HostArch = "x86_64"
        if (($env:PROCESSOR_ARCHITECTURE -match "ARM64") -or ($env:PROCESSOR_ARCHITEW6432 -match "ARM64")) { $HostArch = "arm64" }
    }
    $expected = Normalize-Arch $ExpectedArch

    Log "EgoLite MCP Task 21 platform verification (Windows)"
    Log "host_os=$(if ($HostIsWindows) { 'windows' } else { $env:OS }) host_arch=$HostArch powershell=$($PSVersionTable.PSVersion)"
    if ($HostIsWindows) {
        try {
            $os = Get-CimInstance Win32_OperatingSystem
            Log "os=$($os.Caption) version=$($os.Version) build=$($os.BuildNumber)"
            $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
            Log "cpu=$($cpu.Name.Trim())"
        } catch { Log "os=unavailable ($($_.Exception.Message))" }
    } else {
        Log "note: non-Windows host; runtime checks will be PENDING (static checks still run)"
    }
    Log "started_at=$((Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'))"
    Log ""

    # ---- Resolve package ----
    if (-not $Package) {
        $cand = Get-ChildItem -Path (Join-Path $script:Root "dist") -Filter "*-windows-amd64.zip" -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($cand) { $Package = $cand.FullName }
    }
    if (-not $Package) {
        Log "FAIL: -Package <zip|dir> is required (no dist\*-windows-amd64.zip found)"
        throw "package not specified"
    }
    if (-not (Test-Path -LiteralPath $Package)) { Log "FAIL: package not found: $Package"; throw "package missing" }
    $pkgItem = Get-Item -LiteralPath $Package
    $isolated = Join-Path $workDir "install"
    New-Item -ItemType Directory -Path $isolated -Force | Out-Null
    if (Test-Path -LiteralPath $Package -PathType Container) {
        $pkgDir = Join-Path $isolated "pkg"
        Copy-Item -Recurse -LiteralPath $Package -Destination $pkgDir
    } else {
        $sha = Get-Sha256 $Package
        Log "package_zip=$(Split-Path -Leaf $Package) sha256=$sha bytes=$($pkgItem.Length)"
        $sums = $null
        foreach ($manifestName in @("SHA256SUMS-windows.txt", "SHA256SUMS-windows-amd64.txt")) {
            $candidate = Join-Path (Split-Path -Parent $Package) $manifestName
            if (Test-Path -LiteralPath $candidate) { $sums = $candidate; break }
        }
        if ($sums) {
            $line = Get-Content $sums | Where-Object { $_ -match [regex]::Escape((Split-Path -Leaf $Package)) } | Select-Object -First 1
            if ($line) {
                $want = ($line -split '\s+')[0].ToLowerInvariant()
                if ($want -eq $sha) { Pass "static.zip_checksum_matches_manifest" } else { Fail "static.zip_checksum_matches_manifest" "want=$want got=$sha" }
            } else {
                Fail "static.zip_checksum_matches_manifest" "no entry for $(Split-Path -Leaf $Package) in $sums"
            }
        } else {
            Fail "static.zip_checksum_manifest" "no SHA256SUMS-windows*.txt next to package"
        }
        if ($Package.ToLowerInvariant().EndsWith(".zip")) {
            $pkgDir = Join-Path $isolated "pkg"
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [System.IO.Compression.ZipFile]::ExtractToDirectory($Package, $pkgDir)
        } else {
            Log "FAIL: package is neither directory nor .zip: $Package"; throw "bad package"
        }
        $nested = Join-Path $pkgDir "EgoLiteMCP"
        if (Test-Path -LiteralPath (Join-Path $nested "egomcp.exe")) { $pkgDir = $nested }
    }
    $guiExe = Join-Path $pkgDir "EgoLiteMCP.exe"
    $sidecarExe = Join-Path $pkgDir "egomcp.exe"
    $smokeExe = Join-Path $pkgDir "egosmoke.exe"
    $buildInfo = Join-Path $pkgDir "build-info.txt"
    $script:SidecarExe = $sidecarExe
    Log "package_dir=$pkgDir"
    Log ""

    # ---- Static checks ----
    Log "== static package checks =="
    $biVersion = ""; $biArch = ""; $biPlatform = ""; $biCommit = ""
    foreach ($pair in @(@("desktop", $guiExe), @("sidecar", $sidecarExe), @("egosmoke", $smokeExe), @("build-info", $buildInfo))) {
        if (Test-Path -LiteralPath $pair[1]) { Pass "static.file_$($pair[0])" } else { Fail "static.file_$($pair[0])" "missing=$($pair[1])" }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $pkgDir "README.txt"))) { Fail "static.file_readme" "missing README.txt" } else { Pass "static.file_readme" }
    if (Test-Path -LiteralPath $buildInfo) {
        foreach ($l in Get-Content -LiteralPath $buildInfo) {
            if ($l -match "^version=(.+)$") { $biVersion = $Matches[1].Trim() }
            elseif ($l -match "^arch=(.+)$") { $biArch = $Matches[1].Trim() }
            elseif ($l -match "^platform=(.+)$") { $biPlatform = $Matches[1].Trim() }
            elseif ($l -match "^commit=(.+)$") { $biCommit = $Matches[1].Trim() }
        }
        Log "build_info version=$biVersion arch=$biArch platform=$biPlatform commit=$biCommit"
    }
    if ($biArch -and $expected -eq "unknown") { $expected = Normalize-Arch $biArch }
    if ($expected -eq "unknown") { $expected = $HostArch }
    if ($biArch) {
        if ((Normalize-Arch $biArch) -eq $expected) { Pass "static.build_info_arch=$biArch" } else { Fail "static.build_info_arch" "build_info=$biArch expected=$expected" }
    }
    if ($biPlatform -eq "windows") { Pass "static.build_info_platform=windows" } else { Fail "static.build_info_platform" "got=$biPlatform" }
    $peOk = $true
    foreach ($pair in @(@("desktop", $guiExe), @("sidecar", $sidecarExe), @("egosmoke", $smokeExe))) {
        if (-not (Test-Path -LiteralPath $pair[1])) { continue }
        $a = Get-PEBinaryArch $pair[1]
        Log "binary role=$($pair[0]) format=pe arch=$a"
        if ($a -eq "unknown" -or $a -eq "missing") { Fail "static.binary_format_$($pair[0])" "arch=$a"; $peOk = $false }
        elseif ($a -ne $expected) { Fail "static.binary_arch_$($pair[0])" "arch=$a expected=$expected"; $peOk = $false }
        else { Pass "static.binary_arch_$($pair[0])=$a" }
    }
    if (Test-Path -LiteralPath $guiExe) {
        $subsystem = Get-PESubsystem $guiExe
        if ($subsystem -eq 2) {
            Pass "static.desktop_gui_subsystem" "subsystem=windows(2)"
        } else {
            Fail "static.desktop_gui_subsystem" "subsystem=$subsystem expected=2 (IMAGE_SUBSYSTEM_WINDOWS_GUI)"
        }
        if ($HostIsWindows) {
            try {
                $vi = (Get-Item -LiteralPath $guiExe).VersionInfo
                if ($vi.FileVersion -and $vi.ProductVersion) {
                    Pass "static.desktop_version_info" "FileVersion=$($vi.FileVersion) ProductVersion=$($vi.ProductVersion)"
                } else {
                    Fail "static.desktop_version_info" "FileVersion/ProductVersion missing"
                }
            } catch {
                Fail "static.desktop_version_info" "$($_.Exception.Message)"
            }
        } else {
            Skip "static.desktop_version_info" "VersionInfo requires a Windows host"
        }
    }
    if ($ExpectVersion) {
        if ($biVersion -eq $ExpectVersion) { Pass "static.expected_version=$ExpectVersion" } else { Fail "static.expected_version" "want=$ExpectVersion got=$biVersion" }
    }
    if ($ExpectCommit) {
        if ($biCommit.StartsWith($ExpectCommit)) { Pass "static.expected_commit=$ExpectCommit" } else { Fail "static.expected_commit" "want=$ExpectCommit got=$biCommit" }
    }

    if ($StaticOnly) {
        Log "RESULT platform=windows host=$(if ($HostIsWindows) { 'windows' } else { $env:OS })/$HostArch arch=$expected runtime=static status=$(if ($script:Fail -eq 0) { 'pass' } else { 'fail' })"
        Log "SUMMARY passed=$($script:Pass) failed=$($script:Fail) skipped=$($script:Skip) manual=$($script:Manual)"
        Log "report=$reportFull"
        exit $(if ($script:Fail -eq 0) { 0 } else { 1 })
    }
    if (-not $HostIsWindows) {
        if ($RequireRun) {
            Fail "runtime.pending_but_require_run" "runtime requires Windows/$expected host"
            Log "RESULT platform=windows host=$env:OS/$HostArch arch=$expected runtime=pending status=fail"
            throw "require-run on non-Windows"
        }
        Log "PENDING real run: package arch=$expected format=pe host=$($env:OS)/$HostArch; static validation $(if ($script:Fail -eq 0) { 'PASS' } else { 'FAIL' }), runtime requires Windows/$expected"
        Log "RESULT platform=windows host=$env:OS/$HostArch arch=$expected runtime=pending status=$(if ($script:Fail -eq 0) { 'pass' } else { 'fail' })"
        Log "SUMMARY passed=$($script:Pass) failed=$($script:Fail) skipped=$($script:Skip) manual=$($script:Manual)"
        Log "report=$reportFull"
        exit $(if ($script:Fail -eq 0) { 0 } else { 1 })
    }
    if ($expected -ne $HostArch) {
        if ($RequireRun) {
            Fail "runtime.pending_but_require_run" "package arch=$expected host=$HostArch"
            Log "RESULT platform=windows host=windows/$HostArch arch=$expected runtime=pending status=fail"
            throw "require-run on foreign arch"
        }
        Log "PENDING real run: package arch=$expected is foreign to host windows/$HostArch; static validation passed"
        Log "RESULT platform=windows host=windows/$HostArch arch=$expected runtime=pending status=$(if ($script:Fail -eq 0) { 'pass' } else { 'fail' })"
        Log "SUMMARY passed=$($script:Pass) failed=$($script:Fail) skipped=$($script:Skip) manual=$($script:Manual)"
        Log "report=$reportFull"
        exit $(if ($script:Fail -eq 0) { 0 } else { 1 })
    }
    # ---- ego-browser resolution ----
    if (-not $EgoBrowser) {
        $cmd = Get-Command "ego-browser.exe" -ErrorAction SilentlyContinue
        if (-not $cmd) { $cmd = Get-Command "ego-browser" -ErrorAction SilentlyContinue }
        if ($cmd) { $EgoBrowser = $cmd.Source }
    }
    $isFake = $false
    if (-not $EgoBrowser -or -not (Test-Path -LiteralPath $EgoBrowser)) {
        if ($AllowFakeEgo) {
            $fake = Join-Path $workDir "fakeego.exe"
            $goCmd = Get-Command go -ErrorAction SilentlyContinue
            if ($goCmd -and (Test-Path (Join-Path $script:Root "testdata\fakeego"))) {
                Push-Location $script:Root
                try { $env:GOOS = "windows"; $env:GOARCH = "amd64"; $env:CGO_ENABLED = "0"; & go build -trimpath -o $fake ./testdata/fakeego 2>&1 | Out-Null } finally { Remove-Item Env:GOOS -ErrorAction SilentlyContinue; Remove-Item Env:GOARCH -ErrorAction SilentlyContinue; Remove-Item Env:CGO_ENABLED -ErrorAction SilentlyContinue; Pop-Location }
            }
            if (Test-Path -LiteralPath $fake) { $EgoBrowser = $fake }
        }
    }
    if ($EgoBrowser -and (Test-Path -LiteralPath $EgoBrowser)) {
        $isFake = Test-FakeEgo $EgoBrowser
        if ($isFake -and -not $AllowFakeEgo) {
            Fail "runtime.real_ego_browser_required" "got fakeego; pass -EgoBrowser PATH or -AllowFakeEgo"
            $EgoBrowser = ""
        } else {
            try {
                $captured = Invoke-ProcessCapture $EgoBrowser "--version" ""
                $ev = ($captured.Out + "`n" + $captured.Err).Trim()
                Log "ego_browser=$EgoBrowser version=$ev"
            } catch { Log "ego_browser=$EgoBrowser version=unavailable" }
        }
    } else {
        Fail "runtime.ego_browser_found" "pass -EgoBrowser PATH or set EGOMCP_EGO_BROWSER_PATH"
        $EgoBrowser = ""
    }

    # ---- Relocated install smoke (smoke-sidecar.ps1) ----
    if ($EgoBrowser) {
        Log ""
        Log "== smoke-sidecar.ps1 (relocated install copy: EgoLiteMCP.exe --print-resolution + egosmoke.exe) =="
        $smokeScript = Join-Path $script:Root "scripts\smoke-sidecar.ps1"
        try {
            $smokeOut = & $smokeScript -Dir $pkgDir -EgoBrowser $EgoBrowser -ExpectedArch $expected -RequireRun *>&1
            $smokeOut | ForEach-Object { Log "$_" }
            if (($smokeOut -join "`n") -match "RESULT runtime=tested") { Pass "runtime.smoke_sidecar" } else { Fail "runtime.smoke_sidecar" "no RESULT runtime=tested" }
        } catch {
            Log "$($_.Exception.Message)"
            Fail "runtime.smoke_sidecar" "$($_.Exception.Message)"
        }
    }

    # ---- Core MCP flow + path rules + process tree + firewall ----
    if ($EgoBrowser -and -not $SkipCore) {
        Log ""
        Log "== core MCP checks (doctor / 19 tools / chain / approval / path rules / cancel / network) =="
        $page = $null
        $dataDir = Join-Path $workDir "data"
        $tmpDir = Join-Path $workDir "tmp"
        New-Item -ItemType Directory -Path $dataDir, $tmpDir, (Join-Path $dataDir "uploads") -Force | Out-Null
        $uploadRoot = Join-Path $dataDir "uploads"
        $uploadFile = Join-Path $uploadRoot "Upload-Sample.txt"
        Set-Content -LiteralPath $uploadFile -Value "ego-lite-mcp windows path sample`n" -Encoding ASCII
        try {
            $page = [EgoPlatform.LoopbackServer]::new("win21")
            $st = Start-Sidecar $EgoBrowser $dataDir $tmpDir
            Pass "sidecar.ready" "version=$($st.version) commit=$($st.commit) pid=$($st.pid)"
            if ($ExpectVersion -or $ExpectCommit) {
                $okVer = (-not $ExpectVersion -or $st.version -eq $ExpectVersion) -and (-not $ExpectCommit -or "$($st.commit)".StartsWith($ExpectCommit))
                if ($okVer) { Pass "sidecar.expected_build" } else { Fail "sidecar.expected_build" "version=$($st.version) commit=$($st.commit)" }
            }
            $docR = Invoke-Ipc "system.doctor" @{}
            if ($docR.Ok -and $docR.Result.compatible -eq $true -and $docR.Result.cli_available -eq $true -and $docR.Result.probe_ok -eq $true) {
                Pass "doctor.compatible" "cli=$($docR.Result.run_version) skill=$($docR.Result.skill_version) probe_ok=$($docR.Result.probe_ok)"
            } else {
                Fail "doctor.compatible" "ok=$($docR.Ok) result=$($docR.Result | ConvertTo-Json -Compress -Depth 4)"
            }
            $spacesBefore = $null
            if (-not $isFake) {
                $spacesBefore = Get-EgoSpaces $EgoBrowser
                if ($spacesBefore.PSObject.Properties.Name -contains "OwnCount" -and $spacesBefore.OwnCount -eq 0) {
                    Pass "spaces.baseline" "count=$($spacesBefore.Count) own=$($spacesBefore.OwnCount) user=$($spacesBefore.UserCount)"
                } else {
                    Fail "spaces.baseline" "$($spacesBefore | ConvertTo-Json -Compress -Depth 4)"
                }
            } else {
                Skip "spaces.baseline" "fakeego has no real task spaces"
            }
            $mk = Invoke-Ipc "keys.create" @{ name = "windows-platform"; profile = $Profile }
            $token = $null
            if ($mk.Ok -and $mk.Result.token) {
                $token = $mk.Result.token
                if ($token.StartsWith("egomcp_")) { Pass "key.created_temp" "key_id=$($mk.Result.key.id) profile=$($mk.Result.key.profile)" } else { Fail "key.created_temp" "unexpected token format" }
            } else {
                Fail "key.created_temp" "$($mk.Code) $($mk.Message)"
            }
            $toolsResp = [EgoPlatform.PlatformHttp]::ToolsList($script:SidecarUrl, $token)
            $toolsParsed = $null
            try { $toolsParsed = $toolsResp.Body | ConvertFrom-Json } catch { }
            $toolNames = @()
            if ($toolsParsed -and $toolsParsed.result -and $toolsParsed.result.tools) { $toolNames = @($toolsParsed.result.tools | ForEach-Object { "$($_.name)" }) }
            $core = @("session_create","session_list","session_close","navigate","page_info","snapshot","tabs_list","tab_new","tab_select","tab_close","click","fill","wait_for","extract","screenshot","batch_steps","handoff","resume_request","frp_access_info")
            $adv = @("page_evaluate","cdp_command","file_upload","file_download")
            $toolsOk = ($toolsResp.Status -eq 200) -and ($toolNames.Count -eq 19) -and ((@(Compare-Object ($core | Sort-Object) ($toolNames | Sort-Object))).Count -eq 0) -and ((@($toolNames | Where-Object { $adv -contains $_ })).Count -eq 0)
            if ($toolsOk) { Pass "tools.default_19_core" "count=$($toolNames.Count)" } else { Fail "tools.default_19_core" "status=$($toolsResp.Status) count=$($toolNames.Count) names=$($toolNames -join ',')" }

            $sid = $null; $oldSnap = $null; $shotId = $null
            if ($token) {
                $r = Invoke-Tool $token "session_create" @{}
                if (-not $r.IsError -and $r.SC -and $r.SC.session_id) { $sid = "$($r.SC.session_id)"; Pass "chain.session_create" "session_id=$sid" } else { Fail "chain.session_create" "error=$($r.Error)" }
                if ($sid) {
                    $sg = Invoke-Ipc "sessions.get" @{ id = $sid }
                    if ($sg.Ok -and $sg.Result.session.profile -eq $Profile) { Pass "chain.session_profile" "profile=$($sg.Result.session.profile)" } else { Fail "chain.session_profile" "wanted=$Profile" }
                    $r = Invoke-Tool $token "navigate" @{ browser_session_id = $sid; url = $page.Url("/page/main") }
                    if (-not $r.IsError) { Pass "chain.navigate" } else { Fail "chain.navigate" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "page_info" @{ browser_session_id = $sid }
                    if (-not $r.IsError -and $r.SC -and "$($r.SC.url)".Contains($page.Url("/page/main"))) { Pass "chain.page_info" "url=$($r.SC.url)" } else { Fail "chain.page_info" "error=$($r.Error) url=$($r.SC.url)" }
                    $r = Invoke-Tool $token "snapshot" @{ browser_session_id = $sid; scope = "full_page" }
                    if (-not $r.IsError -and $r.SC -and $r.SC.snapshot_id) { $oldSnap = "$($r.SC.snapshot_id)"; Pass "chain.snapshot" "snapshot_id=$oldSnap" } else { Fail "chain.snapshot" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "click" @{ browser_session_id = $sid; selector = "#start-btn"; snapshot_id = $oldSnap }
                    if (-not $r.IsError) { Pass "chain.click" } else { Fail "chain.click" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "wait_for" @{ browser_session_id = $sid; text = "第 1 次点击"; timeout_ms = 3000 }
                    if (-not $r.IsError) { Pass "chain.wait_for" } else { Fail "chain.wait_for" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "fill" @{ browser_session_id = $sid; selector = "#name-input"; value = "WindowsT21" }
                    if (-not $r.IsError) { Pass "chain.fill" } else { Fail "chain.fill" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "click" @{ browser_session_id = $sid; selector = "#submit-btn" }
                    if (-not $r.IsError) { Pass "chain.submit_click" } else { Fail "chain.submit_click" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "extract" @{ browser_session_id = $sid; mode = "text"; selector = "#greeting" }
                    if ($isFake) {
                        if (-not $r.IsError) { Pass "chain.extract" "content_assert=skipped_fakeego" } else { Fail "chain.extract" "error=$($r.Error)" }
                    } else {
                        $blob = (@($r.SC.items) -join " ") + " " + "$($r.SC.text)"
                        if (-not $r.IsError -and $blob.Contains("你好，WindowsT21")) { Pass "chain.extract" } else { Fail "chain.extract" "error=$($r.Error) items=$($r.SC.items -join ',')" }
                    }
                    $r = Invoke-Tool $token "screenshot" @{ browser_session_id = $sid }
                    if (-not $r.IsError -and $r.SC) { $shotId = "$($r.SC.screenshot_id)"; if (-not $shotId -or $shotId -eq "") { $shotId = "$($r.SC.id)" } }
                    if ($shotId) { Pass "chain.screenshot" "screenshot_id=$shotId" } else { Fail "chain.screenshot" "error=$($r.Error)" }
                    if ($shotId) {
                        $sgShot = Invoke-Ipc "screenshots.get" @{ id = $shotId }
                        $pngOk = $false; $pngLen = 0
                        if ($sgShot.Ok -and $sgShot.Result.data_base64) {
                            try {
                                $bytes = [Convert]::FromBase64String("$($sgShot.Result.data_base64)")
                                $pngLen = $bytes.Length
                                $pngOk = ($bytes.Length -ge 8 -and $bytes[0] -eq 0x89 -and $bytes[1] -eq 0x50 -and $bytes[2] -eq 0x4E -and $bytes[3] -eq 0x47)
                            } catch { }
                        }
                        if ($pngOk) { Pass "chain.screenshot_png" "bytes=$pngLen" } else { Fail "chain.screenshot_png" "len=$pngLen" }
                    }
                    $r = Invoke-Tool $token "handoff" @{ browser_session_id = $sid; reason = "windows platform checks handoff" }
                    if (-not $r.IsError -and $r.SC -and $r.SC.state -eq "waiting_user") { Pass "chain.handoff" } else { Fail "chain.handoff" "error=$($r.Error)" }
                    $r = Invoke-Tool $token "navigate" @{ browser_session_id = $sid; url = $page.Url("/page/main") }
                    if ($r.IsError -and $r.Error -eq "session_handed_off") { Pass "chain.handed_off_blocks" } else { Fail "chain.handed_off_blocks" "isError=$($r.IsError) error=$($r.Error)" }
                    $r = Invoke-Tool $token "resume_request" @{ browser_session_id = $sid; reason = "windows platform checks resume" }
                    $aid = $null
                    if (-not $r.IsError -and $r.SC -and $r.SC.approval_id) { $aid = "$($r.SC.approval_id)"; Pass "chain.resume_request" "approval_id=$aid" } else { Fail "chain.resume_request" "error=$($r.Error)" }
                    if ($aid) {
                        Start-Sleep -Milliseconds 250
                        $apList = Invoke-Ipc "approvals.list" @{}
                        $stillPending = $false
                        if ($apList.Ok -and $apList.Result.approvals) {
                            foreach ($a in @($apList.Result.approvals)) { if ($a.id -eq $aid -and $a.status -eq "awaiting_user_approval") { $stillPending = $true } }
                        }
                        if ($stillPending) { Pass "chain.not_auto_approved" } else { Fail "chain.not_auto_approved" "approval_id=$aid not pending" }
                        $dec = Invoke-Ipc "approvals.decide" @{ id = $aid; decision = "approve" }
                        if ($dec.Ok -and $dec.Result.session.state -eq "active" -and $dec.Result.session.fresh_read_required -eq $true) {
                            Pass "chain.explicit_ipc_approve"
                        } else {
                            Fail "chain.explicit_ipc_approve" "$($dec.Code) $($dec.Message)"
                        }
                        $r = Invoke-Tool $token "click" @{ browser_session_id = $sid; selector = "#start-btn"; snapshot_id = $oldSnap }
                        if ($r.IsError -and $r.Error -eq "snapshot_required") { Pass "chain.old_snapshot_rejected" } else { Fail "chain.old_snapshot_rejected" "isError=$($r.IsError) error=$($r.Error)" }
                        $r = Invoke-Tool $token "snapshot" @{ browser_session_id = $sid }
                        $snap2 = $null
                        if (-not $r.IsError -and $r.SC -and $r.SC.snapshot_id) { $snap2 = "$($r.SC.snapshot_id)"; Pass "chain.fresh_snapshot" }
                        else { Fail "chain.fresh_snapshot" "error=$($r.Error)" }
                        $r = Invoke-Tool $token "click" @{ browser_session_id = $sid; selector = "#start-btn"; snapshot_id = $snap2 }
                        if (-not $r.IsError) { Pass "chain.post_resume_click" } else { Fail "chain.post_resume_click" "error=$($r.Error)" }
                        # The test page updates #count asynchronously ~250ms after
                        # the click. Wait for the visible result before extracting
                        # so this is not a race on faster Windows hosts.
                        $r = Invoke-Tool $token "wait_for" @{ browser_session_id = $sid; text = "第 2 次点击"; timeout_ms = 8000 }
                        if (-not $r.IsError) { Pass "chain.post_resume_wait" } else { Fail "chain.post_resume_wait" "error=$($r.Error)" }
                        $r = Invoke-Tool $token "extract" @{ browser_session_id = $sid; mode = "text"; selector = "#count" }
                        if ($isFake) {
                            if (-not $r.IsError) { Pass "chain.post_resume_extract" "content_assert=skipped_fakeego" } else { Fail "chain.post_resume_extract" "error=$($r.Error)" }
                        } else {
                            $blob = (@($r.SC.items) -join " ") + " " + "$($r.SC.text)"
                            if (-not $r.IsError -and $blob.Contains("2")) { Pass "chain.post_resume_extract" } else { Fail "chain.post_resume_extract" "items=$($r.SC.items -join ',')" }
                        }
                        $r = Invoke-Tool $token "session_close" @{ browser_session_id = $sid }
                        if (-not $r.IsError) { Pass "chain.session_close" } else { Fail "chain.session_close" "error=$($r.Error)" }
                        $sid = $null
                        if ($shotId) {
                            $gone = Invoke-Ipc "screenshots.get" @{ id = $shotId }
                            if ((-not $gone.Ok) -and $gone.Code -eq "screenshot_not_found") { Pass "chain.screenshot_cache_cleared" } else { Fail "chain.screenshot_cache_cleared" "ok=$($gone.Ok) code=$($gone.Code)" }
                        }
                    }
                }
            }

            # ---- Upload path rules (advanced key) ----
            if ($token) {
                $advKey = Invoke-Ipc "keys.create" @{ name = "windows-platform-adv"; profile = $Profile; advanced = @{ file_upload = $true }; advanced_ack = $true }
                if (-not $advKey.Ok -or -not $advKey.Result.token) {
                    Fail "path.adv_key_create" "$($advKey.Code) $($advKey.Message)"
                } else {
                    $advToken = "$($advKey.Result.token)"
                    $advSid = $null
                    try {
                        $r = Invoke-Tool $advToken "session_create" @{}
                        if (-not $r.IsError -and $r.SC.session_id) { $advSid = "$($r.SC.session_id)" }
                        $r = Invoke-Tool $advToken "navigate" @{ browser_session_id = $advSid; url = $page.Url("/page/upload") }
                        $r = Invoke-Tool $advToken "snapshot" @{ browser_session_id = $advSid }
                        $uploadSnap = "$($r.SC.snapshot_id)"
                        $outsideFile = Join-Path $env:SystemRoot "win.ini"
                        if (-not (Test-Path -LiteralPath $outsideFile)) { $outsideFile = Join-Path $env:SystemRoot "System32\drivers\etc\hosts" }
                        $insideNul = $uploadFile + [char]0
                        $invalidCases = @(
                            @("relative", "relative.txt"),
                            @("unc", '\\server\share\file.txt'),
                            @("extended_length", '\\?\C:\Windows\win.ini'),
                            @("device", '\\.\COM1'),
                            @("drive_relative", "C:file.txt"),
                            @("root_relative", '\Windows\win.ini'),
                            @("outside_root", $outsideFile),
                            @("nul", $insideNul)
                        )
                        $pathOk = $true
                        foreach ($case in $invalidCases) {
                            if (-not $uploadSnap) {
                                $rs = Invoke-Tool $advToken "snapshot" @{ browser_session_id = $advSid }
                                $uploadSnap = "$($rs.SC.snapshot_id)"
                            }
                            $ru = Invoke-Tool $advToken "file_upload" @{ browser_session_id = $advSid; local_path = $case[1]; selector = "#file-input"; snapshot_id = $uploadSnap }
                            if ($ru.IsError -and $ru.Error -eq "file_outside_allowed_dir") {
                                Pass "path.upload_reject_$($case[0])"
                            } else {
                                Fail "path.upload_reject_$($case[0])" "isError=$($ru.IsError) error=$($ru.Error)"
                                $pathOk = $false
                            }
                        }
                        # Case-insensitive drive letter of an inside path is accepted.
                        $rs = Invoke-Tool $advToken "snapshot" @{ browser_session_id = $advSid }
                        $uploadSnap = "$($rs.SC.snapshot_id)"
                        $upperPath = $uploadFile.Substring(0, 2).ToUpperInvariant() + $uploadFile.Substring(2)
                        $ru = Invoke-Tool $advToken "file_upload" @{ browser_session_id = $advSid; local_path = $upperPath; selector = "#file-input"; snapshot_id = $uploadSnap }
                        if (-not $ru.IsError) { Pass "path.upload_accept_case_variant" } else { Fail "path.upload_accept_case_variant" "error=$($ru.Error)" }
                        $r = Invoke-Tool $advToken "session_close" @{ browser_session_id = $advSid }
                        $advSid = $null
                    } finally {
                        if ($advSid) { [void](Invoke-Tool $advToken "session_close" @{ browser_session_id = $advSid }) }
                    }
                }
            }
            # Reserved download names: run the Go unit test when Go + repo are available.
            $goCmd = Get-Command go -ErrorAction SilentlyContinue
            $policyTest = Join-Path $script:Root "internal\policy\files_windows_test.go"
            if ($goCmd -and (Test-Path -LiteralPath $policyTest)) {
                Push-Location $script:Root
                try {
                    $previousEap = $ErrorActionPreference
                    $ErrorActionPreference = "Continue"
                    try { $out = & go test ./internal/policy -run "TestSanitizeDownloadNameWindowsReserved" -count=1 2>&1 | Out-String } finally { $ErrorActionPreference = $previousEap }
                    if ($LASTEXITCODE -eq 0 -and $out -match "ok\s+github\.com/yaofeng/ego-lite-mcp/internal/policy") { Pass "path.reserved_download_names_unit_test" } else { Fail "path.reserved_download_names_unit_test" "$($out.Trim())" }
                } finally { Pop-Location }
            } else {
                Skip "path.reserved_download_names" "Go/repo not available here; covered by internal/policy/files_windows_test.go TestSanitizeDownloadNameWindowsReserved"
            }

            # ---- Timeout / cancel / process-tree cleanup (real ego-browser) ----
            if ($token) {
                if ($isFake) {
                    Skip "cancel.timeout_and_cancel" "fakeego cannot simulate a hanging wait_for on Windows"
                } else {
                    $csid = $null
                    try {
                        $r = Invoke-Tool $token "session_create" @{}
                        $csid = "$($r.SC.session_id)"
                        [void](Invoke-Tool $token "navigate" @{ browser_session_id = $csid; url = $page.Url("/page/cancel") })
                        $t0 = Get-Date
                        $to = Invoke-Tool $token "wait_for" @{ browser_session_id = $csid; selector = "#never-timeout"; timeout_ms = 500 }
                        $elapsed = ((Get-Date) - $t0).TotalSeconds
                        Start-Sleep -Milliseconds 300
                        $stAfter = Invoke-Ipc "system.status" @{}
                        if ($to.IsError -and ($to.Error -eq "upstream_error" -or $to.Error -eq "upstream_timeout") -and $elapsed -ge 0.4 -and $stAfter.Ok -and [int]$stAfter.Result.active_children -eq 0) {
                            Pass "cancel.timeout_returns_error" "error=$($to.Error) elapsed=$([Math]::Round($elapsed,3))"
                        } else {
                            Fail "cancel.timeout_returns_error" "isError=$($to.IsError) error=$($to.Error) elapsed=$([Math]::Round($elapsed,3)) children=$($stAfter.Result.active_children)"
                        }
                        # In-flight wait_for cancelled via IPC sessions.cancel.
                        $pending = [EgoPlatform.PlatformHttp]::StartTool($script:SidecarUrl, $token, "wait_for", (ConvertTo-JsonCompact @{ browser_session_id = $csid; selector = "#never-cancel"; timeout_ms = 30000 }))
                        $childPid = $null
                        $deadline = (Get-Date).AddSeconds(10)
                        while ((Get-Date) -lt $deadline) {
                            $stc = Invoke-Ipc "system.status" @{}
                            if ($stc.Ok -and $stc.Result.children) {
                                $ch = @($stc.Result.children)
                                if ($ch.Count -gt 0) { $childPid = [int]$ch[0].pid; break }
                            }
                            Start-Sleep -Milliseconds 100
                        }
                        $cancelRes = Invoke-Ipc "sessions.cancel" @{ id = $csid }
                        $respCancel = [EgoPlatform.PlatformHttp]::EndPending($pending)
                        $rcCancel = Convert-ToolResponse $respCancel
                        Start-Sleep -Milliseconds 300
                        $stAfter2 = Invoke-Ipc "system.status" @{}
                        $childAlive = $false
                        if ($childPid) { $childAlive = ($null -ne (Get-Process -Id $childPid -ErrorAction SilentlyContinue)) }
                        if ($childPid -and $cancelRes.Ok -and [int]$cancelRes.Result.canceled -ge 1 -and $rcCancel.IsError -and $rcCancel.Error -eq "canceled" -and $stAfter2.Ok -and [int]$stAfter2.Result.active_children -eq 0 -and -not $childAlive) {
                            Pass "cancel.session_cancel_kills_tree" "child_pid=$childPid"
                        } else {
                            Fail "cancel.session_cancel_kills_tree" "child_pid=$childPid canceled=$($cancelRes.Result.canceled) error=$($rcCancel.Error) children=$($stAfter2.Result.active_children) alive=$childAlive"
                        }
                        $healthy = Invoke-Ipc "system.status" @{}
                        if ($healthy.Ok) { Pass "cancel.sidecar_healthy_after_cancel" } else { Fail "cancel.sidecar_healthy_after_cancel" }
                        [void](Invoke-Ipc "sessions.close" @{ id = $csid })
                        $csid = $null
                    } finally {
                        if ($csid) { [void](Invoke-Ipc "sessions.close" @{ id = $csid }) }
                    }
                }
            }

            # ---- Firewall / non-loopback guidance ----
            $stNet = Invoke-Ipc "system.status" @{}
            if ($stNet.Ok -and "$($stNet.Result.listen_addr)".StartsWith("127.0.0.1:") -and $stNet.Result.network_mode -eq "loopback") {
                Pass "firewall.loopback_default" "listen_addr=$($stNet.Result.listen_addr)"
            } else {
                Fail "firewall.loopback_default" "listen_addr=$($stNet.Result.listen_addr) mode=$($stNet.Result.network_mode)"
            }
            $rej1 = Invoke-Ipc "settings.update" @{ listen_host = "0.0.0.0"; network_mode = "loopback" }
            if ((-not $rej1.Ok) -and $rej1.Code -eq "plaintext_remote_forbidden") { Pass "net.loopback_rejects_non_loopback" } else { Fail "net.loopback_rejects_non_loopback" "ok=$($rej1.Ok) code=$($rej1.Code)" }
            $rej2 = Invoke-Ipc "settings.update" @{ listen_host = "0.0.0.0"; network_mode = "reverse_proxy" }
            if ((-not $rej2.Ok) -and $rej2.Code -eq "reverse_proxy_requires_loopback") { Pass "net.reverse_proxy_requires_loopback" } else { Fail "net.reverse_proxy_requires_loopback" "ok=$($rej2.Ok) code=$($rej2.Code)" }
            $rej3 = Invoke-Ipc "settings.update" @{ listen_host = "0.0.0.0"; network_mode = "dev_plaintext" }
            if ((-not $rej3.Ok) -and $rej3.Code -eq "plaintext_remote_forbidden") { Pass "net.dev_plaintext_requires_ack" } else { Fail "net.dev_plaintext_requires_ack" "ok=$($rej3.Ok) code=$($rej3.Code)" }

            if (-not $isFake -and $null -ne $spacesBefore) {
                $spacesAfter = Get-EgoSpaces $EgoBrowser
                if ($spacesAfter.PSObject.Properties.Name -contains "OwnCount" -and $spacesAfter.OwnCount -eq $spacesBefore.OwnCount -and $spacesAfter.UserCount -eq $spacesBefore.UserCount) {
                    Pass "spaces.cleaned_unchanged" "before=$($spacesBefore.Count)/$($spacesBefore.OwnCount) after=$($spacesAfter.Count)/$($spacesAfter.OwnCount)"
                } else {
                    Fail "spaces.cleaned_unchanged" "before=$($spacesBefore | ConvertTo-Json -Compress -Depth 3) after=$($spacesAfter | ConvertTo-Json -Compress -Depth 3)"
                }
            }
        } catch {
            Fail "core.completed_without_exception" "$($_.Exception.Message)"
        } finally {
            Stop-Sidecar
            if ($null -ne $page) { try { $page.Dispose() } catch { } }
        }
    } elseif ($SkipCore) {
        Skip "core.checks" "requested_skip"
    }

    # ---- GUI single instance / process lifecycle ----
    Log ""
    Log "== GUI process lifecycle / single instance =="
    if ($SkipGui -or -not $EgoBrowser) {
        Skip "gui.lifecycle" "requested_skip_or_no_ego_browser"
    } elseif (-not (Test-Path -LiteralPath $guiExe)) {
        Fail "gui.lifecycle" "EgoLiteMCP.exe missing"
    } else {
        $guiHome = Join-Path $workDir "gui"
        $guiData = Join-Path $guiHome "data"
        $guiTmp = Join-Path $guiHome "tmp"
        New-Item -ItemType Directory -Path $guiData, $guiTmp -Force | Out-Null
        $lock = Join-Path $guiHome "desktop.lock"
        $guiPort = Get-FreePort
        $guiLog = Join-Path $guiHome "first.err.log"
        $guiOut = Join-Path $guiHome "first.out.log"
        $secondLog = Join-Path $guiHome "second.err.log"
        $savedEnv = Set-ChildEnv @{
            EGOMCP_DATA_DIR = $guiData
            EGOMCP_DESKTOP_LOCK = $lock
            EGOMCP_LISTEN_ADDR = "127.0.0.1:$guiPort"
            EGOMCP_EGO_BROWSER_PATH = $EgoBrowser
            TEMP = $guiTmp
            TMP = $guiTmp
        }
        try {
            $script:GuiProcess = Start-Process -FilePath $guiExe -PassThru -RedirectStandardError $guiLog -RedirectStandardOutput $guiOut
            $guiPid = $script:GuiProcess.Id
            $sidecarPid = 0
            $deadline = (Get-Date).AddSeconds(15)
            while ((Get-Date) -lt $deadline) {
                if ($script:GuiProcess.HasExited) { break }
                if (Test-Path -LiteralPath $lock) {
                    $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$guiPid" -ErrorAction SilentlyContinue)
                    $egomcpKids = @($kids | Where-Object { $_.Name -ieq "egomcp.exe" })
                    if ($egomcpKids.Count -ge 1) { $sidecarPid = [int]$egomcpKids[0].ProcessId; break }
                }
                Start-Sleep -Milliseconds 150
            }
            if ($sidecarPid -gt 0) {
                Pass "gui.first_instance_started" "gui_pid=$guiPid sidecar_pid=$sidecarPid"
                $script:GuiSidecarPid = $sidecarPid
                $second = Start-Process -FilePath $guiExe -PassThru -RedirectStandardError $secondLog -RedirectStandardOutput (Join-Path $guiHome "second.out.log")
                $exited = $second.WaitForExit(8000)
                if (-not $exited) { try { $second.Kill() } catch { } }
                $secondText = ""
                if (Test-Path -LiteralPath $secondLog) { $secondText = Get-Content -LiteralPath $secondLog -Raw -ErrorAction SilentlyContinue }
                if ($exited -and $secondText -match "already running|another") {
                    Pass "gui.single_instance_rejects_second"
                } else {
                    Fail "gui.single_instance_rejects_second" "exited=$exited log=$(("$secondText" -replace "`r?`n", " ").Trim())"
                }
                $stillKids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$guiPid" -ErrorAction SilentlyContinue | Where-Object { $_.Name -ieq "egomcp.exe" })
                if (-not $script:GuiProcess.HasExited -and $stillKids.Count -eq 1 -and [int]$stillKids[0].ProcessId -eq $sidecarPid) {
                    Pass "gui.first_instance_still_running_single_sidecar"
                } else {
                    Fail "gui.first_instance_still_running_single_sidecar" "exited=$($script:GuiProcess.HasExited) children=$($stillKids.Count)"
                }
                Stop-Process -Id $guiPid -Force -ErrorAction SilentlyContinue
                $waitSide = (Get-Date).AddSeconds(4)
                while ((Get-Date) -lt $waitSide) {
                    if ($null -eq (Get-Process -Id $sidecarPid -ErrorAction SilentlyContinue)) { break }
                    Start-Sleep -Milliseconds 150
                }
                if ($null -eq (Get-Process -Id $sidecarPid -ErrorAction SilentlyContinue)) {
                    Pass "gui.sidecar_exits_with_gui_termination"
                } else {
                    Fail "gui.sidecar_exits_with_gui_termination" "sidecar_pid=$sidecarPid still alive"
                    Stop-Process -Id $sidecarPid -Force -ErrorAction SilentlyContinue
                }
            } else {
                $tail = ""
                if (Test-Path -LiteralPath $guiLog) { $tail = "$((Get-Content -LiteralPath $guiLog -Raw -ErrorAction SilentlyContinue) -replace "`r?`n", " ")" }
                Fail "gui.first_instance_started" "lock/sidecar not observed in 15s exited=$($script:GuiProcess.HasExited) log=$($tail.Substring(0, [Math]::Min(300, $tail.Length)))"
            }
        } finally {
            if ($script:GuiProcess -and -not $script:GuiProcess.HasExited) { try { Stop-Process -Id $script:GuiProcess.Id -Force -ErrorAction SilentlyContinue } catch { } }
            if ($script:GuiSidecarPid -gt 0) { try { Stop-Process -Id $script:GuiSidecarPid -Force -ErrorAction SilentlyContinue } catch { } }
            Restore-ChildEnv $savedEnv
        }
    }

    Log ""
    Log "== MANUAL checklist (Windows desktop session) =="
    Manual "window.starts" "EgoLiteMCP.exe 显示管理窗口与 sidecar 运行状态"
    Manual "tray.icon_menu" "托盘图标存在；右键菜单“显示窗口/退出”可用；关窗驻留托盘"
    Manual "approval.dialog" "History 页等待授权高亮 -> 打开显式确认框 -> “授权恢复/拒绝” -> 状态与提示更新"
    Manual "firewall.prompt" "以 network_mode=vpn 且 listen_host 非回环（如 0.0.0.0）启动时，确认 Windows Defender 防火墙提示出现并记录选择；非回环绑定仅允许显式配置"
    Manual "non_loopback.risk_banner" "设置页切换非回环/反向代理模式时显示风险提示与服务实际 URL"
    Manual "settings.save_restart" "修改监听端口保存后服务重启、URL 更新、旧端口关闭"

    Log ""
    Log "RESULT platform=windows host=windows/$HostArch arch=$expected runtime=tested status=$(if ($script:Fail -eq 0) { 'pass' } else { 'fail' })"
    Log "SUMMARY passed=$($script:Pass) failed=$($script:Fail) skipped=$($script:Skip) manual=$($script:Manual)"
    Log "report=$reportFull"
    exit $(if ($script:Fail -eq 0) { 0 } else { 1 })
} catch {
    if ($script:Fail -eq 0) { Fail "script.aborted" "$($_.Exception.Message)" }
    Log "report=$reportFull"
    exit 1
} finally {
    try { Stop-Sidecar } catch { }
    if ($null -ne $script:ReportWriter) { try { $script:ReportWriter.Close() } catch { } }
    if (-not $Keep) { try { Remove-Item -Recurse -Force $workDir -ErrorAction SilentlyContinue } catch { } }
}
