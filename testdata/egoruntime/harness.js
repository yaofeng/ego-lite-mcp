#!/usr/bin/env node
// Sanitized ego-lite nodejs runtime test double for generated adapter scripts.
// It reproduces the real API shapes/option validation recorded by the Intel
// Mac acceptance report:
//   - profiles() returns [{id, name, isDefault}]
//   - createTaskSpace(name, {profileId}) only; rejects legacy {profile}
//   - task.pages()/page.url() return Promises and must be awaited
//   - page.fill(target, value) accepts no options object (no submit option)
//   - page.click target options only accept positive timeout
//   - page.evaluate(string expr) accepts no second argument
//   - no page.bringToFront; tab activation via tab.activate()
//   - CDP requires DOM/CSS/Performance enable first; DOM.querySelector is not
//     available, DOM.getDocument returns a node tree that must be traversed
//   - page.screenshot() returns a PNG file path string
//   - download uses waitForEvent('download') + saveAs(path)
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

function defaultProfiles() {
  return [{ id: 'Default', name: 'Sanitized Display Name', isDefault: true }];
}
if (process.env.HARNESS_PROFILES_JSON) {
  // Initial profiles are seeded on first invocation when state has no profiles.
  try { initialProfiles = JSON.parse(process.env.HARNESS_PROFILES_JSON); } catch (e) {}
}
var initialProfiles = initialProfiles || defaultProfiles();

let state = null;
if (stateFile && fs.existsSync(stateFile)) {
  try { state = JSON.parse(fs.readFileSync(stateFile, 'utf8')); } catch (e) { state = null; }
}
if (!state) {
  state = { profiles: initialProfiles, spaces: {}, nextSpaceId: 101, shotSeq: 0, downloadSeq: 0 };
}
if (!state.profiles || !Array.isArray(state.profiles) || state.profiles.length === 0) state.profiles = initialProfiles;
if (!state.spaces) state.spaces = {};
if (!state.nextSpaceId) state.nextSpaceId = 101;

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

function makeTask(space) {
  const task = {
    get spaceId() { return space.spaceId; },
    get id() { return space.spaceId; },
    get name() { return space.name; },
    get profileId() { return space.profileId; },
    get profileName() { return space.profileName; },
    get ownership() { return space.ownership; },
    pages: async () => { rec('task.pages', { space: space.name }); return [makePage(space)]; },
    tabs: async () => {
      rec('task.tabs', { space: space.name });
      if (!space.tabs) {
        space.tabs = [
          { id: 'tab-1', title: space.title || '测试页', url: space.url || 'about:blank' },
          { id: 'tab-2', title: '新标签页', url: 'about:blank' }
        ];
      }
      return space.tabs.map((t) => ({
        id: t.id, tabId: t.id, title: t.title, url: t.url,
        activate: async () => { rec('tab.activate', { space: space.name, tabId: t.id }); space.activeTab = t.id; }
      }));
    },
    newPage: async (url) => { rec('task.newPage', { space: space.name, url }); space.url = url; return makePage(space); },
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

function makePage(space) {
  const page = {
    url: async () => { rec('page.url', { space: space.name }); return space.url || 'about:blank'; },
    title: async () => { rec('page.title', { space: space.name }); return space.title || ''; },
    goto: async (url) => {
      rec('page.goto', { url });
      space.url = url;
      if (url && url.indexOf('title=') >= 0) space.title = decodeURIComponent(url.split('title=')[1].split('&')[0]);
      else if (!space.title) space.title = 'EgoLite MCP 测试页';
      resolvePendingDownload();
      return {};
    },
    snapshot: async (opts) => {
      rec('page.snapshot', { options: opts === undefined ? null : opts });
      return [
        '- button "运行测试" [ref=1, loc=role:button[name="运行测试"]]',
        '- textbox "姓名输入" [ref=2, loc=role:textbox[name="姓名输入"]]',
        '- link "下载 sample.txt" [ref=3, loc=role:link[name="下载 sample.txt"]]'
      ].join('\n');
    },
    click: async function (target, options) {
      rec('page.click', { target, options: options === undefined ? null : options, argCount: arguments.length });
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
      if (space.pendingDownload && (target.indexOf('download') >= 0 || target.indexOf('role:link') >= 0)) {
        resolvePendingDownload();
      }
      return { clicked: target };
    },
    fill: async function (target, value) {
      rec('page.fill', { target, value, argCount: arguments.length });
      if (arguments.length > 2) throw new Error('page.fill received unknown option: submit');
      if (!target || typeof target !== 'string') throw new Error('fill target must be a non-empty string');
      if (typeof value !== 'string') throw new Error('fill value must be a string');
      return { filled: true };
    },
    press: async (target, key) => { rec('page.press', { target, key }); return {}; },
    evaluate: async function (arg, ...rest) {
      rec('page.evaluate', { argType: typeof arg, restCount: rest.length, value: typeof arg === 'string' ? arg : null });
      if (typeof arg === 'string') {
        if (rest.length > 0) throw new Error('page.evaluate string expression does not accept an argument');
        const expr = arg.trim();
        if (expr === '1+2') return 3;
        if (expr === 'document.title') return space.title || '';
        if (expr === 'location.href') return space.url || '';
        return null;
      }
      if (typeof arg === 'function') {
        try { return await arg(rest[0]); } catch (e) { return { items: [] }; }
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
      rec('page.screenshot', { options: args.length > 0 ? args[0] : null, returnedPath: out });
      return out;
    },
    setInputFiles: async (selector, files) => {
      const list = Array.isArray(files) ? files : [files];
      const results = [];
      for (const f of list) {
        const data = fs.readFileSync(f);
        results.push({ path: f, size: data.length });
      }
      rec('page.setInputFiles', { selector, files: list, sizes: results.map((r) => r.size) });
      return {};
    },
    waitForFileChooser: async () => ({
      setFiles: async (files) => { rec('fileChooser.setFiles', { files: Array.isArray(files) ? files : [files] }); }
    }),
    waitForEvent: (event, opts) => {
      rec('page.waitForEvent', { event, options: opts === undefined ? null : opts });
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
      rec('page.waitForSelector', { selector, options: opts === undefined ? null : opts });
      if (opts && typeof opts.timeout === 'number' && !(opts.timeout > 0)) throw new Error('timeout must be positive');
      return {};
    },
    waitForFunction: async (fn, arg, opts) => { rec('page.waitForFunction', { options: opts === undefined ? null : opts }); return {}; },
    waitForURL: async (fn, opts) => { rec('page.waitForURL', { options: opts === undefined ? null : opts }); return {}; },
    waitForLoadState: async (stateName, opts) => { rec('page.waitForLoadState', { stateName }); return {}; },
    close: async () => { rec('page.close', {}); return {}; },
    cdp: async (method, params) => {
      rec('page.cdp', { method, params: params === undefined ? null : params });
      if (!method || typeof method !== 'string') throw new Error('cdp method must be a non-empty string');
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
        if (method === 'DOM.getDocument') {
          return { root: snapTree() };
        }
        const nodeId = params && params.nodeId;
        if (typeof nodeId !== 'number' || !findNodeInTree(snapTree(), nodeId)) {
          throw new Error('DOM node not found: ' + nodeId);
        }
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
      if (method === 'Page.getNavigationHistory') return { currentIndex: 0, entries: [{ id: 1, url: space.url || 'about:blank', title: space.title || '' }] };
      if (method === 'Runtime.getHeapUsage') return { usedSize: 1024, totalSize: 4096 };
      throw new Error("'" + method + "' wasn't found");
    }
  };
  return page;
}

const enabled = new Set();
let pendingDownloadResolve = null;
function resolvePendingDownload() {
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
  const space = {
    spaceId, name, ownership: 'agent', profileId: prof.id, profileName: prof.name,
    url: 'about:blank', title: '', closed: false, activeTab: 'tab-1'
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