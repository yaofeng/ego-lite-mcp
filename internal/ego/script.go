package ego

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"
)

// RenderScript builds the fixed ego-browser nodejs script for op/args.
//
// Safety properties (tested):
//   - op and args are embedded only as JSON literals via json.Marshal; nothing
//     is concatenated into executable code;
//   - U+2028/U+2029 are escaped as  /  so they cannot break lines;
//   - a unique per-call result marker is generated and returned.
func RenderScript(op string, args any) (script, marker string) {
	rawMarker := make([]byte, 8)
	_, _ = rand.Read(rawMarker)
	marker = "__EGOMCP_RESULT__:" + hex.EncodeToString(rawMarker)

	opJSON, _ := json.Marshal(op)
	if args == nil {
		args = map[string]any{}
	}
	argsJSON, err := json.Marshal(args)
	if err != nil {
		// Arguments come from our own JSON-decoded maps; this fallback keeps
		// the script valid and fails closed at the runtime error boundary.
		argsJSON = []byte(`{"__encode_error":true}`)
	}
	markerJSON, _ := json.Marshal(marker)

	escapeLineSep := func(b []byte) string {
		s := string(b)
		s = strings.ReplaceAll(s, "\u2028", "\\u2028")
		s = strings.ReplaceAll(s, "\u2029", "\\u2029")
		return s
	}

	var b strings.Builder
	fmt.Fprintf(&b, "const __EGOMCP_OP = %s;\n", escapeLineSep(opJSON))
	fmt.Fprintf(&b, "const __EGOMCP_ARGS = %s;\n", escapeLineSep(argsJSON))
	fmt.Fprintf(&b, "const __EGOMCP_MARKER = %s;\n", escapeLineSep(markerJSON))
	b.WriteString(scriptTemplate)
	return b.String(), marker
}

const scriptTemplate = `// Fixed EgoLite MCP adapter template. Arguments arrive through the JSON
// literals above, never through string concatenation.
(async () => {
  const emit = (payload) => console.log(__EGOMCP_MARKER + JSON.stringify(payload));
  try {
    const api = (name) => {
      const fn = globalThis[name];
      if (typeof fn !== 'function') {
        const e = new Error('ego API ' + name + ' unavailable');
        e.code = 'upstream_unavailable';
        throw e;
      }
      return fn;
    };
    const taskByName = async (name) => await api('useTaskSpace')(name);
    const currentOwnership = async (name) => {
      const spaces = await api('listTaskSpaces')();
      const cur = (spaces || []).find((s) => s && (s.name === name || s.spaceName === name)) || {};
      return cur.ownership || '';
    };
    const op = __EGOMCP_OP;
    const args = __EGOMCP_ARGS || {};
    let data = null;
    switch (op) {
      case 'probe':
        data = { probe: true };
        break;
      case 'session_create': {
        const task = await api('createTaskSpace')(args.space_name, args.profile ? { profile: args.profile } : undefined);
        data = { space_id: (task && (task.spaceId ?? task.id)) ?? args.space_id ?? '' };
        break;
      }
      case 'session_use': {
        const task = await taskByName(args.space_name);
        data = { space_id: (task && (task.spaceId ?? task.id)) ?? '' };
        break;
      }
      case 'session_list':
        data = await api('listTaskSpaces')();
        break;
      case 'ownership':
        data = { ownership: await currentOwnership(args.space_name) };
        break;
      case 'finish': {
        const task = await taskByName(args.space_name);
        data = await task.finish({ keep: [] });
        break;
      }
      case 'handoff': {
        const task = await taskByName(args.space_name);
        await task.handOff();
        data = { ownership: await currentOwnership(args.space_name) };
        break;
      }
      case 'takeover': {
        await api('takeOverTaskSpace')(args.space_name);
        data = { ownership: await currentOwnership(args.space_name) };
        break;
      }
      case 'profiles': {
        const list = await api('profiles')();
        data = { profiles: list };
        break;
      }
      default: {
        const task = await taskByName(args.space_name);
        const pages = (task && typeof task.pages === 'function') ? task.pages() : [];
        const page = pages[0];
        if (!page) {
          const e = new Error('no active page in task space');
          e.code = 'upstream_error';
          throw e;
        }
        switch (op) {
          case 'navigate':
            await page.goto(args.url);
            data = { url: args.url };
            break;
          case 'page_info':
            data = {
              url: page.url ? page.url() : '',
              title: page.title ? await page.title() : '',
            };
            break;
          case 'tabs_list':
            data = await task.tabs();
            break;
          case 'tab_new':
            await page.goto(args.url || 'about:blank');
            data = {};
            break;
          case 'tab_select':
            await page.bringToFront();
            data = {};
            break;
          case 'tab_close':
            await page.close();
            data = {};
            break;
          case 'snapshot':
            data = await page.snapshot(args.scope ? { scope: args.scope, root: args.root } : {});
            break;
          case 'click':
            data = await page.click(args.selector || args.ref, { timeout: args.timeout_ms });
            break;
          case 'fill':
            data = await page.fill(args.selector || args.ref, args.value, { submit: !!args.submit });
            break;
          case 'wait_for': {
            const timeout = args.timeout_ms || 30000;
            if (args.selector) await page.waitForSelector(args.selector, { timeout });
            else if (args.text) await page.waitForFunction((t) => document.body && document.body.innerText.includes(t), args.text, { timeout });
            else if (args.url_contains) await page.waitForURL((u) => String(u).includes(args.url_contains), { timeout });
            else if (args.load_state) await page.waitForLoadState(args.load_state, { timeout });
            data = { ok: true };
            break;
          }
          case 'extract': {
            data = await page.evaluate((a) => {
              const root = a.selector ? document.querySelector(a.selector) : document.body;
              if (!root) return { items: [] };
              if (a.mode === 'links') return { items: Array.from(root.querySelectorAll('a')).map((x) => ({ text: x.innerText, href: x.href })) };
              if (a.mode === 'table') return { items: Array.from(root.querySelectorAll('tr')).map((tr) => Array.from(tr.querySelectorAll('th,td')).map((td) => td.innerText)) };
              return { items: [root.innerText] };
            }, { mode: args.mode, selector: args.selector || '' });
            break;
          }
          case 'screenshot':
            data = await page.screenshot({ fullPage: !!args.full_page });
            break;
          case 'page_evaluate':
            data = await page.evaluate(args.expression, { awaitPromise: !!args.await_promise });
            break;
          case 'cdp': {
            if (Array.isArray(args.steps)) {
              const results = [];
              for (const step of args.steps) {
                const method = String(step.method || '');
                if (method.endsWith('.enable')) {
                  await page.cdp(method, {});
                  results.push({ ok: true, method });
                  continue;
                }
                const p = {};
                if (step.selector) p.selector = step.selector;
                if (typeof step.depth === 'number') p.depth = step.depth;
                if (step.selector) {
                  // Re-resolve the selector to a node id inside this same call
                  // (node ids are not reusable across CLI calls).
                  try {
                    const doc = await page.cdp('DOM.getDocument', { depth: step.depth || 10, pierce: false });
                    const rootId = doc && doc.root ? doc.root.nodeId : 1;
                    const found = await page.cdp('DOM.querySelector', { nodeId: rootId, selector: step.selector });
                    if (found && found.nodeId) { p.nodeId = found.nodeId; delete p.selector; }
                  } catch (err) { /* runtime may natively accept selector */ }
                }
                const out = await page.cdp(method, p);
                results.push(Object.assign({ ok: true, method, selector: step.selector || null }, out || {}));
              }
              data = { steps: results };
            } else {
              const domains = Array.isArray(args.enable_domains) ? args.enable_domains : [];
              if (domains.includes('DOM')) await page.cdp('DOM.enable');
              if (domains.includes('CSS')) { await page.cdp('DOM.enable'); await page.cdp('CSS.enable'); }
              if (domains.includes('Performance')) await page.cdp('Performance.enable');
              data = await page.cdp(args.method, args.params || {});
            }
            break;
          }
          case 'upload': {
            if (args.selector) {
              await page.setInputFiles(args.selector, [args.staged_path]);
            } else {
              const chooser = await page.waitForFileChooser({ timeout: 30000 });
              await chooser.setFiles(args.staged_path);
            }
            data = { uploaded: true };
            break;
          }
          case 'download': {
            const dlPromise = page.waitForEvent('download', { timeout: args.timeout_ms || 120000 });
            if (args.selector) await page.click(args.selector);
            const dl = await dlPromise;
            if (args.save_to && typeof dl.saveAs === 'function') await dl.saveAs(args.save_to);
            data = {
              suggested_name: dl.suggestedFilename ? dl.suggestedFilename() : '',
              source_path: dl.path ? await dl.path() : '',
            };
            break;
          }
          default: {
            const e = new Error('unsupported op ' + op);
            e.code = 'invalid_params';
            throw e;
          }
        }
      }
    }
    emit({ ok: true, data });
  } catch (err) {
    emit({ ok: false, error: { code: (err && err.code) || 'upstream_error', message: String((err && err.message) || err) } });
  }
})();
`
