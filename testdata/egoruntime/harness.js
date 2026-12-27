#!/usr/bin/env node
// Sanitized ego-lite nodejs runtime test double for generated adapter scripts.
// It reproduces the real API shapes/option validation recorded by the Intel
// Mac acceptance reports:
//   - profiles() returns [{id, name, isDefault}]
//   - createTaskSpace(name, {profileId}) only; rejects legacy {profile}
//   - task.pages()/page.url() return Promises and must be awaited
//   - task.pages()[0] is NOT necessarily the selected tab; task.tabs() returns
//     [{active, label, openedBy, page, targetId, title, url}] and selection uses
//     task.page(label)
//   - task.newPage() accepts no arguments; navigate the returned page afterwards
//   - page.fill(target, value) accepts no options object (no submit option)
//   - page.click target options only accept positive timeout
//   - page.evaluate(string expr) accepts no second argument
//   - no page.bringToFront
//   - CDP requires DOM/CSS/Performance enable first; DOM.querySelector is not
//     available, DOM.getDocument returns a node tree that must be traversed
//   - page.screenshot() returns a PNG file path string
//   - Emulation device-metrics overrides are CDP-session scoped: they take
//     effect within the round and are reset when the round ends (each CLI
//     invocation starts with no override), matching real ego-browser 0.6.5.x
//   - download uses waitForEvent('download') + saveAs(path)
//   - each tab has independent page URL/title/click/fill state; closing one
//     tab leaves other tabs intact
'use strict';
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const script = fs.readFileSync(0, 'utf8');
const stateFile = process.env.HARNESS_STATE_FILE;
const logFile = process.env.HARNESS_LOG;
const workdir = process.env.HARNESS_WORKDIR || process.cwd();
const pngPath = process.env.HARNESS_PNG || path.join(__dirname, 'sample.png');
const downloadName = process.env.HARNESS_DOWNLOAD_NAME || 'sample.txt';
const downloadContent = process.env.HARNESS_DOWNLOAD_CONTENT || 'sample download content\n';
const failCdpMethods = new Set(String(process.env.HARNESS_FAIL_CDP_METHODS || '').split(',').map((v) => v.trim()).filter(Boolean));

function defaultProfiles() {
  return [{ id: 'Default', name: 'Sanitized Display Name', isDefault: true }];
}
let initialProfiles = defaultProfiles();
if (process.env.HARNESS_PROFILES_JSON) {
  try { initialProfiles = JSON.parse(process.env.HARNESS_PROFILES_JSON); } catch (e) {}
}

let state = null;
if (stateFile && fs.existsSync(stateFile)) {
  try { state = JSON.parse(fs.readFileSync(stateFile, 'utf8')); } catch (e) { state = null; }
}
if (!state) {
  state = { profiles: initialProfiles, spaces: {}, nextSpaceId: 101, shotSeq: 0, downloadSeq: 0 };
}
if (!state.profiles || !Array.isArray(state.profiles) || state.profiles.length === 0) state.profiles = initialProfiles;
if (!state.nextProfileId) state.nextProfileId = 1;
if (!state.spaces) state.spaces = {};
if (!state.nextSpaceId) state.nextSpaceId = 101;
// A new nodejs round opens a fresh CDP session: real ego-browser drops any
// Emulation/Network override from the previous round, so start each invocation
// clean.
for (const sp of Object.values(state.spaces)) {
  for (const t of ((sp && sp.tabs) || [])) {
    t.emulation = null;
    t.userAgent = null;
    t.touch = null;
  }
}

const calls = [];
function rec(api, extra) {
  calls.push(Object.assign({ api }, extra || {}));
}
function save() {
  if (stateFile) fs.writeFileSync(stateFile, JSON.stringify(state));
  if (logFile) fs.writeFileSync(logFile, JSON.stringify({ calls, state }, null, 2));
}

function findSpace(name) {
  return state.spaces[String(name)] || null;
}
function newTab(space, active) {
  const seq = space.nextTab || 2;
  space.nextTab = seq + 1;
  return {
    targetId: 'T' + seq,
    label: 'p' + seq,
    active: !!active,
    url: 'about:blank',
    title: '',
    state: { clicks: 0, value: '' }
  };
}
function activeTab(space) {
  return space.tabs.find((t) => t.active) || space.tabs[0] || null;
}
function setActiveTab(space, tab) {
  for (const t of space.tabs) t.active = (t === tab);
}

function snapTree() {
  return {
    nodeId: 1, nodeType: 9, nodeName: '#document', children: [{
      nodeId: 2, nodeType: 1, nodeName: 'HTML', attributes: [], children: [{
        nodeId: 3, nodeType: 1, nodeName: 'BODY', attributes: ['class', 'page-body'], children: [
          { nodeId: 4, nodeType: 1, nodeName: 'BUTTON', attributes: ['id', 'start-btn', 'class', 'btn primary'] },
          { nodeId: 5, nodeType: 1, nodeName: 'INPUT', attributes: ['id', 'name-input', 'class', 'field'] },
          { nodeId: 6, nodeType: 1, nodeName: 'DIV', attributes: ['id', 'first', 'class', 'box'] },
          { nodeId: 7, nodeType: 1, nodeName: 'DIV', attributes: ['id', 'second', 'class', 'box'] },
          { nodeId: 8, nodeType: 1, nodeName: 'DIV', attributes: ['id', 'styled', 'class', 'styled-box'] },
          { nodeId: 9, nodeType: 1, nodeName: 'A', attributes: ['id', 'download-link', 'href', 'sample.txt'] },
          { nodeId: 10, nodeType: 1, nodeName: 'INPUT', attributes: ['id', 'file-input', 'type', 'file'] }
        ]
      }]
    }]
  };
}
function findNodeInTree(node, nodeId) {
  if (!node) return null;
  if (node.nodeId === nodeId) return node;
  for (const c of (node.children || [])) {
    const f = findNodeInTree(c, nodeId);
    if (f) return f;
  }
  return null;
}
function makeDownload() {
  return {
    suggestedFilename: () => downloadName,
    path: async () => '',
    saveAs: async (dest) => {
      rec('download.saveAs', { destination: dest });
      fs.mkdirSync(path.dirname(dest), { recursive: true });
      fs.writeFileSync(dest, downloadContent);
      return { ok: true };
    }
  };
}
function pageBody(space, tab) {
  return 'tab ' + tab.label + ' title=' + (tab.title || '') + ' clicks=' + tab.state.clicks + ' value=' + tab.state.value;
}

function makePage(space, tab) {
  const page = {
    url: async () => { rec('page.url', { space: space.name, tab: tab.label }); return tab.url || 'about:blank'; },
    title: async () => { rec('page.title', { space: space.name, tab: tab.label }); return tab.title || ''; },
    goto: async (url) => {
      rec('page.goto', { tab: tab.label, url });
      tab.url = url;
      if (url && url.indexOf('title=') >= 0) tab.title = decodeURIComponent(url.split('title=')[1].split('&')[0]);
      else if (!tab.title) tab.title = 'EgoLite MCP 测试页';
      resolvePendingDownload(space);
      return {};
    },
    snapshot: async (opts) => {
      rec('page.snapshot', { tab: tab.label, options: opts === undefined ? null : opts });
      return [
        '- region "' + pageBody(space, tab) + '"',
        '- button "运行测试" [ref=1, loc=role:button[name="运行测试"]]',
        '- textbox "姓名输入" [ref=2, loc=role:textbox[name="姓名输入"]]',
        '- link "下载 sample.txt" [ref=3, loc=role:link[name="下载 sample.txt"]]'
      ].join('\n');
    },
    click: async function (target, options) {
      rec('page.click', { tab: tab.label, target, options: options === undefined ? null : options, argCount: arguments.length });
      if (!target || typeof target !== 'string') throw new Error('click target must be a non-empty string');
      if (target.startsWith('@')) throw new Error('click target ref must be resolved to loc or selector');
      if (options !== undefined) {
        if (options === null || typeof options !== 'object') throw new Error('click options must be an object');
        for (const k of Object.keys(options)) {
          if (k !== 'timeout') throw new Error('page.click received unknown option: ' + k);
        }
        if (options.timeout !== undefined) {
          if (typeof options.timeout !== 'number' || !(options.timeout > 0)) {
            throw new Error('timeout must be a positive number of milliseconds');
          }
        }
      }
      tab.state.clicks += 1;
      if (space.pendingDownload && (target.indexOf('download') >= 0 || target.indexOf('role:link') >= 0)) {
        resolvePendingDownload(space);
      }
      return { clicked: target, tab: tab.label, clicks: tab.state.clicks };
    },
    fill: async function (target, value) {
      rec('page.fill', { tab: tab.label, target, value, argCount: arguments.length });
      if (arguments.length > 2) throw new Error('page.fill received unknown option: submit');
      if (!target || typeof target !== 'string') throw new Error('fill target must be a non-empty string');
      if (typeof value !== 'string') throw new Error('fill value must be a string');
      tab.state.value = value;
      return { filled: true, tab: tab.label };
    },
    press: async (target, key) => { rec('page.press', { tab: tab.label, target, key }); return {}; },
    evaluate: async function (arg, ...rest) {
      rec('page.evaluate', { tab: tab.label, argType: typeof arg, restCount: rest.length, value: typeof arg === 'string' ? arg : null });
      if (typeof arg === 'string') {
        if (rest.length > 0) throw new Error('page.evaluate string expression does not accept an argument');
        const expr = arg.trim();
        if (expr === '1+2') return 3;
        if (expr === 'document.title') return tab.title || '';
        if (expr === 'location.href') return tab.url || '';
        if (expr === 'document.body.innerText') return pageBody(space, tab);
        return null;
      }
      if (typeof arg === 'function') {
        const prev = sandbox.document;
        sandbox.document = {
          body: { innerText: pageBody(space, tab) },
          querySelector: () => ({ innerText: pageBody(space, tab), querySelectorAll: () => [] }),
          querySelectorAll: () => []
        };
        try { return await arg(rest[0]); } catch (e) { return { items: [] }; } finally { sandbox.document = prev; }
      }
      return null;
    },
    screenshot: async (...args) => {
      if (args.length > 0 && args[0] !== undefined) {
        const opts = args[0];
        if (!opts || typeof opts !== 'object') throw new Error('screenshot options must be an object');
        for (const k of Object.keys(opts)) {
          if (k !== 'fullPage' && k !== 'path' && k !== 'selector') throw new Error('page.screenshot received unknown option: ' + k);
        }
      }
      state.shotSeq = (state.shotSeq || 0) + 1;
      const out = path.join(workdir, 'screenshot-' + state.shotSeq + '.png');
      fs.copyFileSync(pngPath, out);
      rec('page.screenshot', { tab: tab.label, options: args.length > 0 ? args[0] : null, returnedPath: out });
      return out;
    },
    setInputFiles: async (selector, files) => {
      const list = Array.isArray(files) ? files : [files];
      const results = [];
      for (const f of list) {
        const data = fs.readFileSync(f);
        results.push({ path: f, size: data.length });
      }
      rec('page.setInputFiles', { tab: tab.label, selector, files: list, sizes: results.map((r) => r.size) });
      return {};
    },
    waitForFileChooser: async () => ({
      setFiles: async (files) => { rec('fileChooser.setFiles', { tab: tab.label, files: Array.isArray(files) ? files : [files] }); }
    }),
    waitForEvent: (event, opts) => {
      rec('page.waitForEvent', { tab: tab.label, event, options: opts === undefined ? null : opts });
      if (event !== 'download') return Promise.reject(new Error('unsupported event ' + event));
      return new Promise((resolve) => {
        space.pendingDownload = true;
        pendingDownloadResolve = () => {
          space.pendingDownload = false;
          pendingDownloadResolve = null;
          resolve(makeDownload());
        };
      });
    },
    waitForSelector: async (selector, opts) => {
      rec('page.waitForSelector', { tab: tab.label, selector, options: opts === undefined ? null : opts });
      if (opts && typeof opts.timeout === 'number' && !(opts.timeout > 0)) throw new Error('timeout must be positive');
      return {};
    },
    waitForFunction: async (fn, arg, opts) => { rec('page.waitForFunction', { tab: tab.label, options: opts === undefined ? null : opts }); return {}; },
    waitForURL: async (fn, opts) => { rec('page.waitForURL', { tab: tab.label, options: opts === undefined ? null : opts }); return {}; },
    waitForLoadState: async (stateName, opts) => { rec('page.waitForLoadState', { tab: tab.label, stateName }); return {}; },
    close: async () => {
      rec('page.close', { tab: tab.label, targetId: tab.targetId });
      const idx = space.tabs.indexOf(tab);
      if (idx >= 0) space.tabs.splice(idx, 1);
      if (space.tabs.length > 0) {
        if (!space.tabs.some((t) => t.active)) space.tabs[0].active = true;
      }
      return { closed: true, tab: tab.label };
    },
    cdp: async (method, params) => {
      rec('page.cdp', { tab: tab.label, method, params: params === undefined ? null : params });
      if (!Array.isArray(state.cdpLog)) state.cdpLog = [];
      state.cdpLog.push({ tab: tab.label, method, params: params === undefined ? null : params });
      if (!method || typeof method !== 'string') throw new Error('cdp method must be a non-empty string');
      if (failCdpMethods.has(method)) {
        const e = new Error('injected CDP failure for ' + method);
        e.code = 'upstream_error';
        throw e;
      }
      if (method === 'DOM.enable') { enabled.add('DOM'); return {}; }
      if (method === 'CSS.enable') {
        if (!enabled.has('DOM')) throw new Error('DOM agent needs to be enabled first.');
        enabled.add('CSS');
        return {};
      }
      if (method === 'Performance.enable') { enabled.add('Performance'); return {}; }
      if (method === 'DOM.querySelector') throw new Error("'DOM.querySelector' wasn't found");
      if (method.startsWith('DOM.')) {
        if (!enabled.has('DOM')) throw new Error('DOM agent needs to be enabled first.');
        if (method === 'DOM.getDocument') return { root: snapTree() };
        const nodeId = params && params.nodeId;
        if (typeof nodeId !== 'number' || !findNodeInTree(snapTree(), nodeId)) throw new Error('DOM node not found: ' + nodeId);
        if (method === 'DOM.describeNode') return { node: { nodeId, nodeName: 'DIV', attributes: [] } };
        if (method === 'DOM.getBoxModel') return { model: { content: [1, 2, 3, 4, 5, 6, 7, 8] } };
        throw new Error("'" + method + "' wasn't found");
      }
      if (method.startsWith('CSS.')) {
        if (!enabled.has('DOM')) throw new Error('DOM agent needs to be enabled first.');
        if (!enabled.has('CSS')) throw new Error('CSS agent needs to be enabled first.');
        if (method === 'CSS.getComputedStyleForNode') {
          const nodeId = params && params.nodeId;
          if (typeof nodeId !== 'number' || !findNodeInTree(snapTree(), nodeId)) throw new Error('DOM node not found: ' + nodeId);
          return { computedStyle: [{ name: 'color', value: 'rgb(255, 0, 0)' }, { name: 'display', value: 'block' }] };
        }
        throw new Error("'" + method + "' wasn't found");
      }
      if (method === 'Performance.getMetrics') {
        if (!enabled.has('Performance')) return { metrics: [] };
        return { metrics: [{ name: 'Timestamp', value: 123.4 }, { name: 'Documents', value: 1 }] };
      }
      if (method === 'Browser.getVersion') return { product: 'HeadlessChrome/158.0.0.0', revision: '@abc', protocolVersion: '1.3' };
      if (method === 'Page.getLayoutMetrics') return { cssLayoutViewport: { clientWidth: 800, clientHeight: 600 }, cssContentSize: { width: 800, height: 1200 } };
      if (method === 'Page.getNavigationHistory') return { currentIndex: 0, entries: [{ id: 1, url: tab.url || 'about:blank', title: tab.title || '' }] };
      if (method === 'Runtime.getHeapUsage') return { usedSize: 1024, totalSize: 4096 };
      if (method === 'Network.setUserAgentOverride') {
        const p = params || {};
        if (typeof p.userAgent !== 'string') throw new Error('Invalid parameters');
        if (p.userAgent === '') {
          tab.userAgent = null;
        } else {
          tab.userAgent = Object.assign({}, p);
        }
        return {};
      }
      if (method === 'Emulation.setTouchEmulationEnabled') {
        const p = params || {};
        if (typeof p.enabled !== 'boolean') throw new Error('Invalid parameters');
        if (!p.enabled) {
          tab.touch = null;
        } else {
          if (!Number.isInteger(p.maxTouchPoints) || p.maxTouchPoints < 1) throw new Error('Invalid parameters');
          tab.touch = { enabled: true, maxTouchPoints: p.maxTouchPoints };
        }
        return {};
      }
      if (method === 'Emulation.setDeviceMetricsOverride') {
        const p = params || {};
        if (!Number.isInteger(p.width) || !Number.isInteger(p.height) || typeof p.deviceScaleFactor !== 'number' || typeof p.mobile !== 'boolean') {
          throw new Error('Invalid parameters');
        }
        const stored = { width: p.width, height: p.height, deviceScaleFactor: p.deviceScaleFactor, mobile: p.mobile };
        if (p.screenWidth !== undefined || p.screenHeight !== undefined) {
          if (!Number.isInteger(p.screenWidth) || !Number.isInteger(p.screenHeight)) throw new Error('Invalid parameters');
          stored.screenWidth = p.screenWidth;
          stored.screenHeight = p.screenHeight;
        }
        if (p.screenOrientation !== undefined) {
          if (!p.screenOrientation || typeof p.screenOrientation !== 'object' || typeof p.screenOrientation.type !== 'string' || !Number.isInteger(p.screenOrientation.angle)) {
            throw new Error('Invalid parameters');
          }
          stored.screenOrientation = { type: p.screenOrientation.type, angle: p.screenOrientation.angle };
        }
        tab.emulation = stored;
        return {};
      }
      if (method === 'Emulation.clearDeviceMetricsOverride') {
        tab.emulation = null;
        return {};
      }
      throw new Error("'" + method + "' wasn't found");
    }
  };
  return page;
}

function makeTask(space) {
  const task = {
    get spaceId() { return space.spaceId; },
    get id() { return space.spaceId; },
    get name() { return space.name; },
    get profileId() { return space.profileId; },
    get profileName() { return space.profileName; },
    get ownership() { return space.ownership; },
    // Deliberately returns tabs in creation order (first tab is always p1) so
    // generated scripts must use task.tabs()/task.page(label) for the selected
    // target instead of relying on pages[0].
    pages: async () => { rec('task.pages', { space: space.name }); return space.tabs.map((t) => makePage(space, t)); },
    tabs: async () => {
      rec('task.tabs', { space: space.name });
      return space.tabs.map((t) => ({
        active: t.active === true,
        label: t.label,
        openedBy: 'agent',
        page: t.label,
        targetId: t.targetId,
        title: t.title,
        url: t.url
      }));
    },
    page: async function (which) {
      rec('task.page', { space: space.name, which: String(which) });
      const tab = space.tabs.find((t) => t.label === String(which) || t.targetId === String(which));
      if (!tab) throw new Error('no page for tab: ' + which);
      setActiveTab(space, tab);
      return makePage(space, tab);
    },
    newPage: async function () {
      rec('task.newPage', { space: space.name, argCount: arguments.length });
      if (arguments.length > 0) throw new Error('task.newPage does not accept arguments');
      const tab = newTab(space, false);
      space.tabs.push(tab);
      setActiveTab(space, tab);
      return makePage(space, tab);
    },
    handOff: async () => {
      rec('task.handOff', { space: space.name });
      space.ownership = 'agentDelegatedToUser';
      return {};
    },
    finish: async (opts) => {
      rec('task.finish', { space: space.name, options: opts });
      if (opts && opts.keep !== undefined && !Array.isArray(opts.keep)) throw new Error('keep must be an array');
      space.closed = true;
      space.ownership = 'agent';
      return { spaceId: space.spaceId, closedSpace: true, ownership: space.ownership };
    }
  };
  return task;
}

const enabled = new Set();
let pendingDownloadResolve = null;
function resolvePendingDownload(space) {
  if (pendingDownloadResolve) pendingDownloadResolve();
}

const sandbox = {
  console: {
    log: (...args) => { process.stderr.write(args.map((a) => String(a)).join(' ') + '\n'); },
    error: (...args) => { process.stderr.write(args.map((a) => String(a)).join(' ') + '\n'); }
  },
  document: {
    body: { innerText: '' },
    querySelector: () => null,
    querySelectorAll: () => []
  }
};
const ctx = vm.createContext(sandbox);
function setAPI(name, fn) { sandbox[name] = fn; ctx[name] = fn; }

setAPI('profiles', async () => {
  rec('profiles', {});
  return state.profiles.map((p) => Object.assign({}, p));
});
if (process.env.HARNESS_NO_CREATE_PROFILE !== '1') {
  setAPI('createProfile', async (name) => {
    rec('createProfile', { name: name === undefined ? null : name });
    const trimmed = String(name === undefined || name === null ? '' : name).trim();
    if (!trimmed) {
      const e = new Error('createProfile name is required');
      e.code = 'invalid_params';
      throw e;
    }
    if (process.env.HARNESS_CREATE_PROFILE_EMPTY_ID === '1') {
      return { id: '', name: trimmed };
    }
    const id = 'profile-' + (state.nextProfileId++);
    const prof = { id, name: trimmed, isDefault: false };
    state.profiles.push(prof);
    return Object.assign({}, prof);
  });
}
setAPI('createTaskSpace', async function (name, options) {
  rec('createTaskSpace', { name, options: options === undefined ? null : options, argCount: arguments.length });
  if (!name || typeof name !== 'string') throw new Error('createTaskSpace name is required');
  if (options !== undefined) {
    if (!options || typeof options !== 'object') throw new Error('createTaskSpace options must be an object');
    for (const k of Object.keys(options)) {
      if (k !== 'profileId') {
        throw new Error('createTaskSpace received unknown option: ' + k + '. Expected: await createTaskSpace(name, { profileId? })');
      }
    }
  }
  const profileId = (options && options.profileId) || (state.profiles[0] && state.profiles[0].id);
  const prof = state.profiles.find((p) => p.id === profileId);
  if (!prof) throw new Error('createTaskSpace unknown profileId: ' + profileId);
  const spaceId = state.nextSpaceId++;
  const t1 = { targetId: 'T1', label: 'p1', active: true, url: 'about:blank', title: '', state: { clicks: 0, value: '' } };
  const space = {
    spaceId, name, ownership: 'agent', profileId: prof.id, profileName: prof.name,
    closed: false, tabs: [t1], nextTab: 2
  };
  state.spaces[name] = space;
  return makeTask(space);
});
setAPI('listTaskSpaces', async () => {
  rec('listTaskSpaces', {});
  return Object.values(state.spaces).filter((s) => !s.closed).map((s) => ({
    spaceId: s.spaceId, id: s.spaceId, name: s.name, ownership: s.ownership,
    profileId: s.profileId, profileName: s.profileName
  }));
});
setAPI('useTaskSpace', async (name) => {
  rec('useTaskSpace', { name });
  const space = findSpace(name);
  if (!space) throw new Error('task space not found: ' + name);
  return makeTask(space);
});
setAPI('takeOverTaskSpace', async (name) => {
  rec('takeOverTaskSpace', { name });
  const space = findSpace(name);
  if (!space) throw new Error('task space not found: ' + name);
  space.ownership = 'agent';
  return makeTask(space);
});

(async () => {
  try {
    const ret = vm.runInContext(script, ctx, { filename: 'egomcp-adapter.js' });
    if (ret && typeof ret.then === 'function') await ret;
  } catch (e) {
    process.stderr.write('[harness] script error: ' + String((e && e.stack) || e) + '\n');
  } finally {
    save();
  }
})();