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
    const findSpace = (spaces, name) => (spaces || []).find((s) => s && (s.name === name || s.spaceName === name || String(s.spaceId ?? s.id ?? '') === String(name))) || {};
    const currentOwnership = async (name) => {
      const spaces = await api('listTaskSpaces')();
      return findSpace(spaces, name).ownership || '';
    };
    const listTabs = async (task) => {
      if (!task || typeof task.tabs !== 'function') return [];
      try {
        const tabs = await task.tabs();
        return Array.isArray(tabs) ? tabs : [];
      } catch (e) {
        return [];
      }
    };
    const tabMatches = (t, want) => {
      if (!t || want === undefined || want === null || String(want) === '') return false;
      const w = String(want);
      const vals = [t.targetId, t.id, t.tabId, t.pageId, t.label, t.index];
      for (const v of vals) {
        if (v !== undefined && v !== null && String(v) === w) return true;
      }
      return false;
    };
    const pageFromTab = async (task, tab, tabs) => {
      if (!tab) return null;
      const label = tab.label ?? tab.targetId ?? tab.id;
      if (label !== undefined && typeof task.page === 'function') {
        try {
          const p = await task.page(label);
          if (p) return p;
        } catch (e) {
          if (!tab.page) {
            const pages = (typeof task.pages === 'function') ? await task.pages() : [];
            const idx = Array.isArray(tabs) ? tabs.indexOf(tab) : -1;
            if (Array.isArray(pages) && idx >= 0 && pages[idx]) return pages[idx];
            const err = new Error('selected tab target cannot be opened: ' + String((e && e.message) || e));
            err.code = 'tab_target_invalid';
            throw err;
          }
        }
      }
      if (tab.page) {
        try {
          return (typeof tab.page.then === 'function') ? await tab.page : tab.page;
        } catch (e) {}
      }
      const pages = (typeof task.pages === 'function') ? await task.pages() : [];
      const idx = Array.isArray(tabs) ? tabs.indexOf(tab) : -1;
      if (Array.isArray(pages) && idx >= 0 && pages[idx]) return pages[idx];
      return null;
    };
    const tabTargetId = (tab) => {
      if (!tab) return '';
      for (const v of [tab.targetId, tab.id, tab.tabId, tab.label]) {
        if (v !== undefined && v !== null && String(v) !== '') return String(v);
      }
      return '';
    };
    const pageTargetId = (page, fallback) => {
      if (fallback) return fallback;
      if (page) {
        try {
          const v = page.targetId;
          if (v !== undefined && v !== null && String(v) !== '') return String(v);
        } catch (e) {}
      }
      return '';
    };
    const resolveCurrentPage = async (task, args) => {
      const tabs = await listTabs(task);
      const target = String((args && args.selected_tab) || '').trim();
      if (target) {
        const tab = tabs.find((t) => tabMatches(t, target));
        if (!tab) {
          const e = new Error('selected tab target is no longer available: ' + target);
          e.code = 'tab_target_invalid';
          throw e;
        }
        const p = await pageFromTab(task, tab, tabs);
        if (!p) {
          const e = new Error('selected tab target cannot be resolved to a page: ' + target);
          e.code = 'tab_target_invalid';
          throw e;
        }
        return { page: p, targetId: pageTargetId(p, tabTargetId(tab)) };
      }
      const active = tabs.find((t) => t && t.active);
      if (active) {
        try {
          const p = await pageFromTab(task, active, tabs);
          if (p) return { page: p, targetId: pageTargetId(p, tabTargetId(active)) };
        } catch (e) {}
      }
      const pages = (task && typeof task.pages === 'function') ? await task.pages() : [];
      if (Array.isArray(pages) && pages.length > 0) return { page: pages[0], targetId: pageTargetId(pages[0], '') };
      if (task && task.page) return { page: task.page, targetId: pageTargetId(task.page, '') };
      return { page: null, targetId: '' };
    };
    const pageUrl = async (page) => {
      if (!page) return '';
      try {
        return typeof page.url === 'function' ? String(await page.url()) : String(page.url || '');
      } catch (e) {
        return '';
      }
    };
    const resolveTarget = async (page, args) => {
      if (args.selector) return args.selector;
      let ref = String(args.ref || '').trim();
      if (!ref) return ref;
      if (ref.startsWith('@')) ref = ref.slice(1);
      if (/^[0-9]+$/.test(ref)) {
        try {
          const snap = String(await page.snapshot());
          const marker = '[ref=' + ref + ', loc=';
          const idx = snap.indexOf(marker);
          if (idx >= 0) {
            const rest = snap.slice(idx + marker.length);
            const nl = rest.indexOf('\n');
            let line = nl >= 0 ? rest.slice(0, nl) : rest;
            line = line.trim();
            if (line.endsWith(']')) line = line.slice(0, -1).trim();
            if (line) return line;
          }
        } catch (e) {}
        return '@' + ref;
      }
      return args.ref;
    };
    const clickOn = async (page, target, timeoutMs) => {
      if (typeof timeoutMs === 'number' && timeoutMs > 0) {
        return await page.click(target, { timeout: timeoutMs });
      }
      return await page.click(target);
    };
    // CDP helpers: node ids are call-local; selectors are re-resolved inside
    // this CLI call by reading DOM.getDocument and walking the returned tree
    // (no cached node ids; DOM.querySelector is not part of the whitelist).
    const cdpAttrs = (node) => {
      const out = {};
      const arr = node && node.attributes;
      if (Array.isArray(arr)) {
        for (let i = 0; i + 1 < arr.length; i += 2) out[String(arr[i])] = String(arr[i + 1]);
      }
      return out;
    };
    const matchesSimpleSelector = (node, selector) => {
      if (!node || (node.nodeType !== undefined && node.nodeType !== 1)) return false;
      const s = String(selector || '').trim();
      if (!s) return false;
      const attrs = cdpAttrs(node);
      const attrM = /^\[([A-Za-z0-9_-]+)=["']?([^"'\]]*)["']?\]$/.exec(s);
      if (attrM) {
        const v = attrs[attrM[1]];
        return v !== undefined && v === attrM[2];
      }
      if (/[\s>+~,:]/.test(s)) return false;
      let rest = s;
      let tag = '';
      const tagM = /^([A-Za-z][A-Za-z0-9-]*)/.exec(rest);
      if (tagM) { tag = tagM[1].toLowerCase(); rest = rest.slice(tagM[1].length); }
      let wantId = '';
      const wantClasses = [];
      while (rest.length > 0) {
        if (rest[0] === '#') {
          const m = /^#([A-Za-z0-9_-]+)/.exec(rest);
          if (!m) return false;
          wantId = m[1]; rest = rest.slice(m[0].length);
        } else if (rest[0] === '.') {
          const m = /^\.([A-Za-z0-9_-]+)/.exec(rest);
          if (!m) return false;
          wantClasses.push(m[1]); rest = rest.slice(m[0].length);
        } else {
          return false;
        }
      }
      if (tag && String(node.nodeName || '').toLowerCase() !== tag) return false;
      if (wantId && attrs.id !== wantId) return false;
      if (wantClasses.length > 0) {
        const cls = (attrs.class || '').split(/\s+/).filter(Boolean);
        for (const c of wantClasses) if (!cls.includes(c)) return false;
      }
      return true;
    };
    const findNodeBySelector = (node, selector) => {
      if (!node) return null;
      if (matchesSimpleSelector(node, selector)) return node;
      const children = node.children || [];
      for (const child of children) {
        const found = findNodeBySelector(child, selector);
        if (found) return found;
      }
      return null;
    };
    const resolveCdpNodeId = async (page, selector, depth) => {
      const d = Math.min(10, Math.max(4, Number(depth) || 4));
      const doc = await page.cdp('DOM.getDocument', { depth: d, pierce: false });
      const root = (doc && (doc.root || doc)) || null;
      const node = findNodeBySelector(root, selector);
      if (!node || typeof node.nodeId !== 'number') {
        const e = new Error('selector did not match any node: ' + selector);
        e.code = 'element_not_found';
        throw e;
      }
      return node.nodeId;
    };
    const enableCdpDomain = async (page, domain) => {
      if (domain === 'DOM') await page.cdp('DOM.enable', {});
      else if (domain === 'CSS') { await page.cdp('DOM.enable', {}); await page.cdp('CSS.enable', {}); }
      else if (domain === 'Performance') await page.cdp('Performance.enable', {});
    };
    const applyEmulationProfile = async (page, profile) => {
      if (!profile || typeof profile !== 'object' || Array.isArray(profile)) return;
      if (profile.user_agent && typeof profile.user_agent === 'object' && !Array.isArray(profile.user_agent)) {
        await page.cdp('Network.setUserAgentOverride', profile.user_agent);
      }
      if (profile.touch && typeof profile.touch === 'object' && !Array.isArray(profile.touch)) {
        await page.cdp('Emulation.setTouchEmulationEnabled', profile.touch);
      }
      if (profile.metrics && typeof profile.metrics === 'object' && !Array.isArray(profile.metrics)) {
        await page.cdp('Emulation.setDeviceMetricsOverride', profile.metrics);
      }
    };
    const op = __EGOMCP_OP;
    const args = __EGOMCP_ARGS || {};
    let data = null;
    switch (op) {
      case 'probe':
        data = { probe: true };
        break;
      case 'session_create': {
        const opts = args.profile_id ? { profileId: args.profile_id } : undefined;
        const task = await api('createTaskSpace')(args.space_name, opts);
        data = {
          space_id: (task && (task.spaceId ?? task.id ?? task.spaceID ?? task.space_id)) ?? args.space_id ?? '',
          profile_id: (task && (task.profileId ?? task.profile_id)) ?? args.profile_id ?? '',
          ownership: (task && task.ownership) || ''
        };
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
      case 'profile_create': {
        const name = String(args.name ?? '').trim();
        if (!name) {
          const e = new Error('profile name is required');
          e.code = 'invalid_params';
          throw e;
        }
        let createProfileFn = null;
        if (typeof globalThis.createProfile === 'function') {
          createProfileFn = globalThis.createProfile.bind(globalThis);
        } else if (globalThis.ego && typeof globalThis.ego.createProfile === 'function') {
          createProfileFn = globalThis.ego.createProfile.bind(globalThis.ego);
        }
        if (!createProfileFn) {
          const e = new Error('createProfile is not supported by this ego-lite runtime');
          e.code = 'profile_create_unsupported';
          throw e;
        }
        const created = await createProfileFn(name);
        let id = '';
        let outName = name;
        if (created && typeof created === 'object') {
          id = String(created.id ?? created.profileId ?? '').trim();
          if (created.name !== undefined && created.name !== null && String(created.name).trim() !== '') {
            outName = String(created.name).trim();
          }
        } else if (typeof created === 'string') {
          id = created.trim();
        }
        if (!id) {
          const e = new Error('createProfile returned no profile id');
          e.code = 'upstream_protocol_error';
          throw e;
        }
        data = { id, name: outName };
        break;
      }
      default: {
        const task = await taskByName(args.space_name);
        switch (op) {
          case 'tabs_list':
            data = await task.tabs();
            break;
          case 'tab_new': {
            const beforeTabs = await listTabs(task);
            const beforeIds = {};
            for (const t of beforeTabs) {
              const id = String(t.targetId ?? t.id ?? t.tabId ?? t.label ?? '');
              if (id) beforeIds[id] = true;
            }
            let newPage = null;
            if (typeof task.newPage === 'function') {
              // Real runtime: task.newPage() takes no arguments; navigate afterwards.
              newPage = await task.newPage();
            } else if (typeof task.newTab === 'function') {
              newPage = await task.newTab();
            } else {
              const picked = await resolveCurrentPage(task, args);
              newPage = picked ? picked.page : null;
            }
            if (!newPage) {
              const pages = (typeof task.pages === 'function') ? await task.pages() : [];
              if (Array.isArray(pages) && pages.length > 0) newPage = pages[pages.length - 1];
            }
            if (args.url && newPage && typeof newPage.goto === 'function') await newPage.goto(args.url);
            const tabs = await listTabs(task);
            const newTab = tabs.find((t) => {
              const id = String(t.targetId ?? t.id ?? t.tabId ?? t.label ?? '');
              return id && !beforeIds[id];
            }) || tabs.find((t) => t && t.active) || tabs[tabs.length - 1];
            let newTabId = '';
            let newLabel = '';
            if (newTab) {
              newTabId = String(newTab.targetId ?? newTab.id ?? newTab.tabId ?? newTab.label ?? '');
              newLabel = String(newTab.label ?? '');
            }
            data = { tab_id: newTabId, target_id: newTabId, label: newLabel, url: args.url || '' };
            break;
          }
          case 'tab_select': {
            const want = String(args.tab_id ?? '');
            if (!want) {
              const e = new Error('tab_id is required');
              e.code = 'invalid_params';
              throw e;
            }
            const tabs = await listTabs(task);
            const tab = tabs.find((t) => tabMatches(t, want));
            if (!tab) {
              const e = new Error('tab not found: ' + want);
              e.code = 'tab_target_invalid';
              throw e;
            }
            const selectedPage = await pageFromTab(task, tab, tabs);
            if (!selectedPage) {
              const e = new Error('tab cannot be selected: ' + want);
              e.code = 'tab_target_invalid';
              throw e;
            }
            const targetId = String(tab.targetId ?? tab.id ?? tab.tabId ?? tab.label ?? want);
            const label = String(tab.label ?? tab.targetId ?? '');
            data = { tab_id: want, target_id: targetId, label, selected: true };
            break;
          }
          case 'tab_close': {
            const tabs = await listTabs(task);
            let want = String(args.tab_id ?? '').trim();
            if (!want) want = String(args.selected_tab ?? '').trim();
            let tab = null;
            if (want) {
              tab = tabs.find((t) => tabMatches(t, want));
              if (!tab) {
                const e = new Error('tab not found: ' + want);
                e.code = 'tab_target_invalid';
                throw e;
              }
            } else {
              tab = tabs.find((t) => t && t.active) || tabs[0] || null;
              if (!tab) {
                const e = new Error('no tab available to close');
                e.code = 'tab_target_invalid';
                throw e;
              }
            }
            const targetPage = await pageFromTab(task, tab, tabs);
            if (!targetPage || typeof targetPage.close !== 'function') {
              const e = new Error('tab cannot be closed: ' + want);
              e.code = 'tab_target_invalid';
              throw e;
            }
            await targetPage.close();
            const targetId = String(tab.targetId ?? tab.id ?? tab.tabId ?? tab.label ?? '');
            const label = String(tab.label ?? '');
            data = { tab_id: want || targetId, target_id: targetId, label, closed: true };
            break;
          }
          default: {
            const current = await resolveCurrentPage(task, args);
            const page = current ? current.page : null;
            const targetId = (current && current.targetId) || '';
            if (!page) {
              const e = new Error('no active page in task space');
              e.code = 'upstream_error';
              throw e;
            }
            if (targetId && args.emulations && typeof args.emulations === 'object' && !Array.isArray(args.emulations) &&
                Object.prototype.hasOwnProperty.call(args.emulations, targetId)) {
              await applyEmulationProfile(page, args.emulations[targetId]);
            }
            switch (op) {
          case 'navigate':
            await page.goto(args.url);
            data = { url: args.url };
            break;
          case 'page_info': {
            const info = { url: await pageUrl(page), title: '' };
            if (typeof page.title === 'function') info.title = await page.title();
            data = info;
            break;
          }
          case 'snapshot':
            data = await page.snapshot(args.scope ? { scope: args.scope, root: args.root } : {});
            break;
          case 'click': {
            const target = await resolveTarget(page, args);
            data = await clickOn(page, target, args.timeout_ms);
            break;
          }
          case 'fill': {
            const target = await resolveTarget(page, args);
            // Real runtime page.fill(selector, value) rejects unknown options such as submit.
            await page.fill(target, args.value);
            if (args.submit) {
              if (typeof page.press === 'function') await page.press(target, 'Enter');
              else if (page.keyboard && typeof page.keyboard.press === 'function') await page.keyboard.press('Enter');
              else {
                const e = new Error('submit is not supported by this ego-browser runtime');
                e.code = 'unsupported_operation';
                throw e;
              }
            }
            data = { filled: true, submitted: !!args.submit };
            break;
          }
          case 'wait_for': {
            const timeout = (typeof args.timeout_ms === 'number' && args.timeout_ms > 0) ? args.timeout_ms : 30000;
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
          case 'screenshot': {
            let shot;
            if (args.selector || args.full_page) {
              const o = {};
              if (args.full_page) o.fullPage = true;
              if (args.selector) o.selector = args.selector;
              shot = await page.screenshot(o);
            } else {
              shot = await page.screenshot();
            }
            data = (typeof shot === 'string') ? { path: shot } : shot;
            break;
          }
          case 'page_evaluate':
            // Real runtime rejects a second argument for string expressions.
            data = await page.evaluate(args.expression);
            break;
          case 'cdp': {
            if (args.handoff_clear) {
              const profiles = args.emulation_profiles;
              if (!(targetId && profiles && typeof profiles === 'object' && !Array.isArray(profiles) &&
                  Object.prototype.hasOwnProperty.call(profiles, targetId))) {
                data = { steps: [], target_id: targetId, skipped: true };
                break;
              }
              const profile = profiles[targetId] || {};
              const cleared = [];
              const clearOne = async (method, params) => {
                try {
                  await page.cdp(method, params);
                  cleared.push({ ok: true, method });
                } catch (e) {
                  cleared.push({ ok: false, method, error: { code: (e && e.code) || 'upstream_error', message: String((e && e.message) || e) } });
                }
              };
              if (profile.user_agent) await clearOne('Network.setUserAgentOverride', { userAgent: '' });
              if (profile.touch) await clearOne('Emulation.setTouchEmulationEnabled', { enabled: false });
              if (profile.metrics) await clearOne('Emulation.clearDeviceMetricsOverride', {});
              data = { steps: cleared, target_id: targetId, skipped: false };
              break;
            }
            if (Array.isArray(args.steps)) {
              const results = [];
              for (const step of args.steps) {
                const method = String(step.method || '');
                if (step.enable) {
                  await enableCdpDomain(page, String(step.enable));
                  results.push({ ok: true, enabled: step.enable });
                  continue;
                }
                if (Array.isArray(step.domains)) {
                  for (const d of step.domains) await enableCdpDomain(page, String(d));
                  results.push({ ok: true, enabled: step.domains });
                  continue;
                }
                if (method.endsWith('.enable')) {
                  await enableCdpDomain(page, method.slice(0, -'.enable'.length));
                  results.push({ ok: true, method });
                  continue;
                }
                if (!method) {
                  const e = new Error('cdp method must be a non-empty string');
                  e.code = 'upstream_error';
                  throw e;
                }
                const p = {};
                if (step.selector) {
                  p.nodeId = await resolveCdpNodeId(page, step.selector, step.depth);
                  if (typeof step.depth === 'number') p.depth = step.depth;
                } else if (typeof step.depth === 'number') {
                  p.depth = step.depth;
                }
                if (step.params && typeof step.params === 'object' && !Array.isArray(step.params)) {
                  for (const k of Object.keys(step.params)) p[k] = step.params[k];
                }
                const out = await page.cdp(method, p);
                results.push(Object.assign({ ok: true, method, selector: step.selector || null }, out || {}));
              }
              data = { steps: results, target_id: targetId };
            } else {
              const domains = Array.isArray(args.enable_domains) ? args.enable_domains : [];
              for (const d of domains) await enableCdpDomain(page, String(d));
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
            const timeoutMs = (typeof args.timeout_ms === 'number' && args.timeout_ms > 0) ? args.timeout_ms : 120000;
            const dlPromise = page.waitForEvent('download', { timeout: timeoutMs });
            if (args.selector || args.ref) {
              const target = await resolveTarget(page, args);
              await clickOn(page, target, args.timeout_ms);
            } else if (args.url) {
              try { await page.goto(args.url); } catch (e) {}
            }
            const dl = await dlPromise;
            if (args.save_to) {
              if (typeof dl.saveAs === 'function') await dl.saveAs(args.save_to);
              else {
                const e = new Error('runtime download does not support saveAs');
                e.code = 'upstream_error';
                throw e;
              }
            }
            data = {
              suggested_name: dl.suggestedFilename ? dl.suggestedFilename() : '',
              source_path: dl.path ? await dl.path() : ''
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
      }
    }
    emit({ ok: true, data });
  } catch (err) {
    emit({ ok: false, error: { code: (err && err.code) || 'upstream_error', message: String((err && err.message) || err) } });
  }
})();
`
