// Service worker: one native messaging port to the core per profile.
// It forwards tab state from content scripts to the core and speech from the core to tabs.

import initReadingRules, { capture_allowed, normalize_url } from "./generated/reading_rules.js";
import { panelKey } from "./lib/panel_pick.js";
import { createProfileStore } from "./lib/profile.js";
import { createBrowserActions } from "./lib/browser_actions.js";

const HOST = "dev.memexinbrowser.relay";
const PROTOCOL = 1;
const BACKOFF_S = [1, 2, 4, 8, 16, 30];
const EXT_VERSION = chrome.runtime.getManifest().version;

let port = null;
let connecting = false;
let connected = false;
let attempt = 0;
let reconnectTimer = null;
let lastError = null;
let reqSeq = 0;
let readingRulesReady;
function loadReadingRules() {
  readingRulesReady ??= initReadingRules({
    module_or_path: chrome.runtime.getURL("generated/reading_rules_bg.wasm"),
  }).catch((error) => {
    readingRulesReady = undefined;
    throw error;
  });
  return readingRulesReady;
}
async function allowedBrowserSource(url, quote) {
  await loadReadingRules();
  if (!capture_allowed(url, "", quote || "")) return false;
  const { hidden_sites: hidden = [] } = await chrome.storage.local.get(["hidden_sites"]);
  return !hidden.includes(new URL(url).origin);
}

const browserActions = createBrowserActions({
  panel: chrome.runtime.getURL("sidepanel/sidepanel.html"),
  allowed: allowedBrowserSource,
  async perform(action, { windowId, tabId }) {
    if (action.kind === "open") {
      await chrome.tabs.create({ url: action.url, windowId });
      return true;
    }
    // The extension has no tabs permission. Ask only the bound tab's top frame for its URL.
    const source = await chrome.tabs.sendMessage(tabId, { type: "browser_action_source" }, { frameId: 0 }).catch(() => null);
    const allowed = typeof source?.url === "string" && await allowedBrowserSource(source.url, action.quote);
    const tab = await chrome.tabs.get(tabId).catch(() => null);
    if (!tab) return "source_closed";
    if (tab.incognito) return "unavailable";
    if (tab.windowId !== windowId) return "source_window_changed";
    if (typeof source?.url !== "string") return "receiver_unavailable";
    if (normalize_url(source.url) !== normalize_url(action.url)) return "source_changed";
    if (!allowed) return "excluded";
    try {
      const response = await chrome.tabs.sendMessage(tab.id, {
        type: "approved_page_action", kind: action.kind, url: source.url, quote: action.quote,
      }, { frameId: 0 });
      return response?.ok === true ? true : response?.reason || "receiver_unavailable";
    } catch (_) {
      return "receiver_unavailable";
    }
  },
});
let browserActionLog = Promise.resolve();

function logBrowserAction(kind, result) {
  browserActionLog = browserActionLog.then(async () => {
    const { harness_browser_log: log = [] } = await chrome.storage.local.get(["harness_browser_log"]);
    await chrome.storage.local.set({
      harness_browser_log: [...log.slice(-99), { at: new Date().toISOString(), kind, ok: result.ok }],
    });
  }).catch(() => {});
}
const pending = new Map(); // req_id -> sendResponse
const feedQueue = [];
let feedWork = Promise.resolve();
const tabs = new Map(); // tab_id -> last tab message (re-sent after reconnect)

const profiles = createProfileStore(chrome.storage.local);
const profile = () => profiles.get();
const errorText = (e) => String(e && e.message ? e.message : e);
// Row ids the side panel asks for: positive integers, each once, at most 50.
const logIds = (v) => (Array.isArray(v) ? [...new Set(v.filter((i) => Number.isSafeInteger(i) && i > 0))].slice(0, 50) : []);

async function publishStatus() {
  try {
    await chrome.storage.session.set({ core_status: { connected, lastError, attempt } });
  } catch (_) {
    /* storage.session unavailable */
  }
}

function send(msg) {
  if (!port) return false;
  try {
    port.postMessage(msg);
    return true;
  } catch (_) {
    return false;
  }
}

async function toTab(tabId, msg) {
  try {
    await chrome.tabs.sendMessage(tabId, msg);
  } catch (_) {
    /* tab has no content script (chrome://, store pages) or was closed */
  }
}

async function toAllTabs(msg) {
  const all = await chrome.tabs.query({});
  await Promise.all(all.map((t) => toTab(t.id, { ...msg, tab_id: t.id })));
}

function scheduleReconnect() {
  if (reconnectTimer) return;
  const delay = BACKOFF_S[Math.min(attempt, BACKOFF_S.length - 1)] * 1000;
  attempt += 1;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    connect();
  }, delay);
}

function onDisconnect() {
  const err = chrome.runtime.lastError;
  if (err && !lastError) lastError = err.message;
  port = null;
  connected = false;
  for (const [, respond] of pending) respond({ type: "error", code: "core_disconnected", message: "코어와 연결이 끊겼어요." });
  pending.clear();
  publishStatus();
  toAllTabs({ type: "cat_state", state: "not_recording" });
  scheduleReconnect();
}

async function onCoreMessage(msg) {
  if (!msg || typeof msg !== "object") return;
  switch (msg.type) {
    case "welcome":
      connected = true;
      attempt = 0;
      lastError = null;
      publishStatus();
      for (const m of tabs.values()) send(m);
      feedWork = feedWork.then(async () => {
        const options = await chrome.storage.local.get(["youtube_recording", "hidden_sites"]);
        if (options.youtube_recording !== true || (options.hidden_sites || []).includes("https://www.youtube.com")) {
          feedQueue.length = 0;
          return;
        }
        while (feedQueue.length && send(feedQueue[0])) feedQueue.shift();
      }).catch(() => {});
      await toAllTabs({ type: "resync" });
      break;
    case "speak":
    case "dot":
      if (Number.isInteger(msg.tab_id)) await toTab(msg.tab_id, msg);
      break;
    case "cat_state":
      if (Number.isInteger(msg.tab_id)) await toTab(msg.tab_id, msg);
      else await toAllTabs(msg);
      break;
    case "log":
    case "memory_saved":
    case "memory_results":
    case "memory_deleted":
    case "memory_imported":
    case "memory_dashboard":
    case "wiki_built":
    case "youtube_cleared":
    case "memory_error": {
      const respond = pending.get(msg.req_id);
      if (respond) {
        pending.delete(msg.req_id);
        respond(msg);
      }
      break;
    }
    case "soul":
      await chrome.storage.session.set({ soul_name: msg.soul_name }).catch(() => {});
      break;
    case "core_unavailable":
      lastError = "코어를 시작하지 못했어요.";
      publishStatus();
      break;
    case "error":
      lastError = `${msg.code}: ${msg.message}`;
      publishStatus();
      break;
    default:
      break;
  }
}

async function connect() {
  if (port || connecting) return;
  connecting = true;
  let p;
  try {
    p = await profile();
  } catch (e) {
    // Storage failed: without a profile id there is no hello. Report it and try again later.
    lastError = errorText(e);
    publishStatus();
    scheduleReconnect();
    return;
  } finally {
    connecting = false;
  }
  if (port) return;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    lastError = String(e && e.message ? e.message : e);
    port = null;
    publishStatus();
    toAllTabs({ type: "cat_state", state: "not_recording" });
    scheduleReconnect();
    return;
  }
  port.onMessage.addListener((m) => {
    onCoreMessage(m);
  });
  port.onDisconnect.addListener(onDisconnect);
  send({
    type: "hello",
    client: "extension",
    protocol: PROTOCOL,
    profile_id: p.profile_id,
    profile_name: p.profile_name,
    ext_version: EXT_VERSION,
  });
}

async function openPanel(tabId) {
  try {
    await chrome.sidePanel.open({ tabId });
    await chrome.storage.local.set({ panel_open_method: "sidePanel.open" });
    return { ok: true, method: "sidePanel.open" };
  } catch (e) {
    await chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true }).catch(() => {});
    const error = String(e && e.message ? e.message : e);
    await chrome.storage.local.set({ panel_open_method: "action_click", panel_open_error: error });
    return { ok: false, method: "action_click", error };
  }
}

function requestMemory(fields, respond, timeout = 15000) {
  const req_id = `r${++reqSeq}`;
  const timer = setTimeout(() => {
    pending.delete(req_id);
    respond({ type: "memory_error", code: "memory_timeout" });
  }, timeout);
  const finish = (reply) => {
    clearTimeout(timer);
    pending.delete(req_id);
    respond(reply);
  };
  pending.set(req_id, finish);
  if (!send({ ...fields, req_id })) finish({ type: "memory_error", code: "core_disconnected" });
}

async function saveActivePage(windowId, respond) {
  try {
    if (!Number.isInteger(windowId)) return respond({ type: "memory_error", code: "capture_excluded" });
    const [tab] = await chrome.tabs.query({ active: true, windowId });
    if (!Number.isInteger(tab?.id) || tab.incognito) {
      return respond({ type: "memory_error", code: "capture_excluded" });
    }
    const snapshot = await chrome.tabs.sendMessage(tab.id, { type: "capture_page" }, { frameId: 0 });
    if (!snapshot) return respond({ type: "memory_error", code: "capture_excluded" });
    await loadReadingRules();
    if (!capture_allowed(snapshot.url, snapshot.title, snapshot.body)) {
      return respond({ type: "memory_error", code: "capture_excluded" });
    }
    requestMemory({ ...snapshot, type: "save_page" }, respond);
  } catch (_) {
    respond({ type: "memory_error", code: "capture_excluded" });
  }
}

async function importHistory() {
  if (!await chrome.permissions.contains({ permissions: ["history"] })) {
    return { type: "memory_error", code: "history_permission" };
  }
  const { hidden_sites: hiddenSites = [] } = await chrome.storage.local.get("hidden_sites");
  const items = await chrome.history.search({ text: "", startTime: 0, maxResults: 1000 });
  await loadReadingRules();
  const pages = [];
  const seen = new Set();
  for (const item of items) {
    if (typeof item.url !== "string" || item.url.length > 4096) continue;
    let url;
    try {
      url = new URL(item.url);
    } catch (_) {
      continue;
    }
    if (!["http:", "https:"].includes(url.protocol) || hiddenSites.includes(url.origin)) continue;
    const title = (item.title || "").slice(0, 300);
    if (!capture_allowed(item.url, title, "")) continue;
    const key = normalize_url(item.url);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    pages.push({ url: item.url, title });
  }
  let added = 0;
  for (let index = 0; index < pages.length; index += 25) {
    const batch = pages.slice(index, index + 25);
    const reply = await new Promise((resolve) => requestMemory({ type: "import_history", pages: batch }, resolve));
    if (reply.type !== "memory_imported") return { ...reply, added };
    added += reply.added;
  }
  return { type: "memory_imported", added };
}

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!msg || typeof msg !== "object") return false;
  const tabId = sender.tab && sender.tab.id;
  switch (msg.type) {
    case "browser_action_preview":
    case "browser_action_confirm": {
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      const operation = msg.type === "browser_action_preview"
        ? (Number.isInteger(msg.window_id) && msg.window_id >= 0
          && (msg.action?.kind === "open" || (Number.isInteger(msg.tab_id) && msg.tab_id >= 0))
          ? browserActions.prepare(msg.action, sender.url, { windowId: msg.window_id, tabId: msg.tab_id })
          : Promise.resolve({ ok: false, reason: "unavailable" }))
        : browserActions.confirm(msg, sender.url);
      operation.then(result => {
        if (msg.type === "browser_action_confirm") logBrowserAction(result.kind || "unknown", result);
        sendResponse(result);
      }, () => sendResponse({ ok: false, reason: "unavailable" }));
      return true;
    }
    case "tab": {
      if (tabId == null) return false;
      const m = { type: "tab", tab_id: tabId, url: String(msg.url || ""), visible: !!msg.visible };
      tabs.set(tabId, m);
      send(m);
      sendResponse({ connected });
      return false;
    }
    case "input":
      // From content/input.js in the page or one of its frames: typing happened now, or age_ms ago
      // for the last key of a burst, which is reported when the reporter's gap ends.
      if (tabId != null) {
        const m = { type: "input", tab_id: tabId };
        if (Number.isInteger(msg.age_ms) && msg.age_ms > 0) m.age_ms = msg.age_ms;
        send(m);
      }
      return false;
    case "shown":
      if (Number.isInteger(msg.utterance_id)) send({ type: "shown", utterance_id: msg.utterance_id });
      return false;
    case "open_panel":
      if (tabId == null) return false;
      // Opened from a dot: this window's panel lists the rows the dot stood for first (see sidepanel.js).
      if (Number.isInteger(sender.tab.windowId)) {
        chrome.storage.session.set({ [panelKey(sender.tab.windowId)]: logIds(msg.ids) }).catch(() => {});
      }
      openPanel(tabId).then(sendResponse, (e) => sendResponse({ ok: false, error: errorText(e) }));
      return true;
    case "youtube_feed_event": {
      if (sender.frameId !== 0 || !sender.tab || sender.tab.incognito) return false;
      let page;
      try {
        page = new URL(sender.url);
      } catch (_) {
        return false;
      }
      if (page.origin !== "https://www.youtube.com") return false;
      const event = msg.event;
      if (!event || typeof event !== "object") return false;
      const homeKinds = ["health", "impression", "recommendation"];
      if (!(page.pathname === "/" && homeKinds.includes(event.kind))
          && !(page.pathname === "/results" && event.kind === "search")) return false;
      feedWork = feedWork.then(async () => {
        const options = await chrome.storage.local.get(["youtube_recording", "hidden_sites"]);
        if (options.youtube_recording !== true || (options.hidden_sites || []).includes(page.origin)) return;
        const message = { type: "youtube_feed_event", event };
        if (!connected || !send(message)) {
          feedQueue.push(message);
          if (feedQueue.length > 100) feedQueue.shift();
        }
      }).catch(() => {});
      return false;
    }
    case "set_youtube_recording":
    case "clear_youtube": {
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      feedWork = feedWork.then(async () => {
        const enabled = msg.type === "set_youtube_recording" && msg.enabled === true;
        await chrome.storage.local.set({ youtube_recording: enabled });
        if (!enabled) feedQueue.length = 0;
        if (msg.type === "clear_youtube") requestMemory({ type: "clear_youtube" }, sendResponse);
        else sendResponse({ ok: true });
      }).catch(() => sendResponse({ ok: false }));
      return true;
    }
    case "memory_dashboard":
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      requestMemory({ type: "memory_dashboard" }, sendResponse);
      return true;
    case "build_wiki":
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      requestMemory({ type: "build_wiki", topic: msg.topic }, sendResponse, 90000);
      return true;
    case "save_page":
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      saveActivePage(msg.windowId, sendResponse);
      return true;
    case "search_memory":
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      requestMemory({ type: "search_memory", query: msg.query, mode: msg.mode }, sendResponse);
      return true;
    case "delete_memory":
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      requestMemory({ type: "delete_memory", page_id: msg.page_id, url: msg.url }, sendResponse);
      return true;
    case "import_history":
      if (sender.url !== chrome.runtime.getURL("sidepanel/sidepanel.html")) return false;
      importHistory().then(sendResponse, () => sendResponse({ type: "memory_error", code: "history_failed" }));
      return true;
    case "get_log": {
      const req_id = `r${++reqSeq}`;
      const ask = { type: "get_log", limit: Math.min(Number(msg.limit) || 50, 500), req_id };
      const ids = logIds(msg.ids);
      if (ids.length) ask.ids = ids;
      if (!send(ask)) {
        sendResponse({ type: "error", code: "core_disconnected", message: "코어에 연결되어 있지 않아요." });
        return false;
      }
      pending.set(req_id, sendResponse);
      return true;
    }
    case "set_profile_name": {
      const name = String(msg.name || "").trim().slice(0, 100);
      if (!name) return false;
      chrome.storage.local
        .set({ profile_name: name })
        .then(() => {
          send({ type: "set_profile_name", name });
          sendResponse({ ok: true });
        })
        .catch((e) => sendResponse({ ok: false, error: errorText(e) }));
      return true;
    }
    case "get_status":
      profile()
        .then((p) => sendResponse({ connected, lastError, ...p }))
        .catch((e) => sendResponse({ connected, lastError: errorText(e) }));
      return true;
    default:
      return false;
  }
});

function forgetTab(tabId) {
  tabs.delete(tabId);
  send({ type: "tab_closed", tab_id: tabId });
}

chrome.tabs.onRemoved.addListener(forgetTab);
// A tab that starts loading another document forgets the old page, its typing included; the new page
// reports itself again if the cat runs there.
chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (change.status === "loading") forgetTab(tabId);
});

// The toolbar button always opens the side panel too, so the panel stays reachable
// even where sidePanel.open() from a page click is not accepted.
chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true }).catch(() => {});

chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
connect();
