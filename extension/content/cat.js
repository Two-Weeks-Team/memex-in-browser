// Content script: draws the cat companion in a closed shadow root and reports tab state.
// Content scripts cannot use static imports, so the pure modules are loaded with import().
// Page text is read on an explicit save request. Form input and editable regions are excluded.

(async () => {
  if (globalThis.__mibCatLoaded) return;
  globalThis.__mibCatLoaded = true;

  const url = (p) => chrome.runtime.getURL(p);
  const [{ init, reduce, sameView, BUBBLE_MS }, { bubbleModel }, { createBubbleGate, createBubbleHold },
    { PRIVATE_SELECTOR, watchReading }, { watchVisibleImages }] = await Promise.all([
    import(url("lib/cat_state.js")),
    import(url("lib/bubble.js")),
    import(url("lib/bubble_gate.js")),
    import(url("lib/reading.js")),
    import(url("lib/visible_images.js")),
  ]);

  const origin = location.origin;
  const posKey = "pos:" + origin;
  const stored = await chrome.storage.local.get(["hidden_sites", posKey]);
  const isHiddenSite = (list) => Array.isArray(list) && list.includes(origin);
  // On a hidden site the cat is built but not attached; it appears when the site is shown again.
  const hiddenAtStart = isHiddenSite(stored.hidden_sites);

  const STATE_LABEL = {
    idle: "쉬는 중",
    recording: "기록 중",
    not_recording: "기록 안 함",
    bubble: "할 말이 있어요",
    dot: "할 말이 있어요. 누르면 보여요",
  };

  // ---- DOM (closed shadow root, styles stay inside) ----
  const host = document.createElement("memex-in-browser-root");
  const shadow = host.attachShadow({ mode: "closed" });
  const style = document.createElement("style");
  style.textContent = `
    :host { all: initial; }
    .wrap { position: fixed; right: 16px; bottom: 16px; z-index: 2147483647; display: flex; flex-direction: column;
            align-items: flex-end; gap: 8px; font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif;
            color: #1d1d1f; }
    .wrap.placed { right: auto; bottom: auto; }
    .bubble { display: none; max-width: 280px; background: #fff; border: 1px solid #d2d2d7; border-radius: 12px;
              padding: 10px 12px; box-shadow: 0 4px 16px rgba(0,0,0,.12); }
    .wrap[data-state="bubble"] .bubble { display: block; }
    .bubble p { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
    .bubble ul { margin: 6px 0 0; padding: 0 0 0 16px; }
    .bubble a { color: #0a58ca; overflow-wrap: anywhere; }
    .cat { position: relative; width: 64px; height: 64px; border-radius: 50%; background: #fff; border: 1px solid #d2d2d7;
           box-shadow: 0 2px 8px rgba(0,0,0,.12); cursor: grab; touch-action: none; padding: 0; }
    .cat:focus-visible { outline: 2px solid #0a58ca; outline-offset: 2px; }
    .cat img { width: 56px; height: 56px; margin: 4px; pointer-events: none; user-select: none; }
    .wrap[data-state="not_recording"] .cat img { opacity: .45; filter: grayscale(1); }
    .wrap[data-state="recording"] .cat { border-color: #c0392b; }
    .dot { display: none; position: absolute; top: 2px; right: 2px; width: 12px; height: 12px; border-radius: 50%;
           background: #e67e22; border: 2px solid #fff; }
    .wrap[data-state="dot"] .dot { display: block; }
    .close { display: none; position: absolute; top: -6px; left: -6px; width: 22px; height: 22px; border-radius: 50%;
             border: 1px solid #d2d2d7; background: #fff; color: #1d1d1f; font-size: 13px; line-height: 18px; cursor: pointer; padding: 0; }
    .cat:hover .close, .cat:focus-within .close, .close:focus-visible { display: block; }
    @media (prefers-color-scheme: dark) {
      .wrap { color: #f5f5f7; }
      .bubble, .cat, .close { background: #1d1d1f; border-color: #424245; color: #f5f5f7; }
      .bubble a { color: #6cb4ff; }
    }
  `;
  const wrap = document.createElement("div");
  wrap.className = "wrap";
  const bubble = document.createElement("div");
  bubble.className = "bubble";
  bubble.setAttribute("role", "status");
  bubble.setAttribute("aria-live", "polite");
  const cat = document.createElement("div");
  cat.className = "cat";
  cat.setAttribute("role", "button");
  cat.tabIndex = 0;
  const img = document.createElement("img");
  img.src = url("assets/cat-placeholder.svg");
  img.alt = "";
  const dot = document.createElement("span");
  dot.className = "dot";
  const close = document.createElement("button");
  close.className = "close";
  close.type = "button";
  close.textContent = "×";
  close.setAttribute("aria-label", "이 사이트에서 고양이 숨기기");
  cat.append(img, dot, close);
  wrap.append(bubble, cat);
  shadow.append(style, wrap);
  if (!hiddenAtStart) document.documentElement.appendChild(host);

  function applyPos(p) {
    if (!p || !Number.isFinite(p.left) || !Number.isFinite(p.top)) return;
    const left = Math.min(Math.max(0, p.left), Math.max(0, window.innerWidth - 72));
    const top = Math.min(Math.max(0, p.top), Math.max(0, window.innerHeight - 72));
    wrap.classList.add("placed");
    wrap.style.left = left + "px";
    wrap.style.top = top + "px";
  }
  applyPos(stored[posKey]);

  // ---- messaging ----
  async function send(msg) {
    try {
      return await chrome.runtime.sendMessage(msg);
    } catch (_) {
      return undefined; // extension reloaded or service worker restarting
    }
  }

  // ---- state ----
  let state = init();
  let timer = null;
  // "shown" and the dismissal timer wait until the user can actually see the bubble.
  const gate = createBubbleGate({
    isVisible: () => document.visibilityState === "visible" && host.isConnected,
    ack: (id) => send({ type: "shown", utterance_id: id }),
    startTimer: () => startBubbleTimer(),
  });

  function render() {
    wrap.dataset.state = state.name;
    cat.setAttribute("aria-label", `Memex in Browser 고양이: ${STATE_LABEL[state.name] || state.name}`);
    if (state.name === "bubble") {
      const model = bubbleModel(state);
      const p = document.createElement("p");
      p.textContent = model.text;
      const nodes = [p];
      if (model.links.length) {
        const ul = document.createElement("ul");
        for (const l of model.links) {
          const li = document.createElement("li");
          const a = document.createElement("a");
          a.href = l.url;
          a.target = "_blank";
          a.rel = "noopener noreferrer";
          a.textContent = l.title;
          li.append(a);
          ul.append(li);
        }
        nodes.push(ul);
      }
      bubble.replaceChildren(...nodes);
    } else {
      bubble.replaceChildren();
    }
  }

  function startBubbleTimer() {
    clearTimeout(timer);
    const id = state.utteranceId;
    timer = setTimeout(() => dispatch({ type: "bubble_timeout", utterance_id: id }), BUBBLE_MS);
  }

  function dispatch(event) {
    const before = state;
    state = reduce(state, event);
    if (state === before) return;
    if (!sameView(before, state)) render(); // a dot that only waits keeps the open bubble's nodes
    if (state.name === "bubble" && (before.name !== "bubble" || before.utteranceId !== state.utteranceId)) {
      gate.entered(state.utteranceId, state.ids);
    }
    if (state.name !== "bubble") {
      clearTimeout(timer);
      gate.left();
    }
  }

  const hold = createBubbleHold({
    pause: () => clearTimeout(timer),
    resume: () => {
      if (state.name === "bubble") startBubbleTimer();
    },
  });
  bubble.addEventListener("pointerenter", () => hold.pointerEnter());
  bubble.addEventListener("pointerleave", () => hold.pointerLeave());
  bubble.addEventListener("focusin", () => hold.focusIn());
  bubble.addEventListener("focusout", (e) => hold.focusOut(bubble.contains(e.relatedTarget)));
  bubble.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || state.name !== "bubble") return;
    cat.focus(); // the focused link is about to disappear with the bubble
    dispatch({ type: "bubble_close" });
  });

  // ---- tab state (typing is reported by content/input.js) ----
  let lastUrl = location.href;
  function reportTab() {
    lastUrl = location.href;
    const visible = !gate.removed && document.visibilityState === "visible";
    send({ type: "tab", url: location.href, visible });
  }
  const reading = watchReading(() => !gate.removed && host.isConnected);
  const images = watchVisibleImages(() => !gate.removed && host.isConnected);

  document.addEventListener("visibilitychange", () => {
    reportTab();
    gate.visibilityChanged();
  });
  window.addEventListener("popstate", reportTab);
  window.addEventListener("hashchange", reportTab);
  setInterval(() => {
    if (location.href !== lastUrl) {
      reading.refresh();
      images.refresh();
      reportTab(); // pushState navigation in single-page apps
    }
  }, 1000);

  function snapshotPage() {
    const article = document.querySelector("main article, article, main, [role=main]") || document.body;
    if (!article) return null;
    const walker = document.createTreeWalker(article, NodeFilter.SHOW_TEXT);
    const excluded = `${PRIVATE_SELECTOR}, button`;
    const parts = [];
    let size = 0;
    while (size < 64000 && walker.nextNode()) {
      const node = walker.currentNode;
      const parent = node.parentElement;
      const text = node.data.trim();
      if (!text || !parent || parent.closest(excluded) || !parent.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
      const part = text.slice(0, 64000 - size);
      parts.push(part);
      size += part.length + 1;
    }
    return {
      url: location.href,
      title: document.title.slice(0, 300),
      body: parts.join("\n"),
      reading: reading.snapshot(),
      images: images.snapshot(),
    };
  }

  function locateQuote(quote, highlight) {
    const root = document.querySelector("main, article") || document.body;
    if (!root || typeof quote !== "string" || !quote || quote.length > 300) return false;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const excluded = `${PRIVATE_SELECTOR}, button, script, style`;
    while (walker.nextNode()) {
      const node = walker.currentNode;
      const parent = node.parentElement;
      const offset = node.data.indexOf(quote);
      if (offset < 0 || !parent || parent.closest(excluded)
          || !parent.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
      parent.scrollIntoView({ block: "center", behavior: "instant" });
      if (highlight) {
        const range = document.createRange();
        range.setStart(node, offset);
        range.setEnd(node, offset + quote.length);
        const selection = window.getSelection();
        selection?.removeAllRanges();
        selection?.addRange(range);
      }
      return true;
    }
    return false;
  }

  chrome.runtime.onMessage.addListener((msg, sender, reply) => {
    if (!msg || typeof msg !== "object") return;
    if (msg.type === "capture_page") {
      reply(gate.removed ? null : snapshotPage());
      return;
    }
    if (msg.type === "browser_action_source") {
      reply(sender.id === chrome.runtime.id && !gate.removed ? { url: location.href } : null);
      return;
    }
    if (msg.type === "approved_page_action") {
      if (sender.id !== chrome.runtime.id || gate.removed) {
        reply({ ok: false, reason: "unavailable" });
        return;
      }
      if (msg.url !== location.href) {
        reply({ ok: false, reason: "source_changed" });
        return;
      }
      const ok = (msg.kind === "scroll" || msg.kind === "highlight")
        && locateQuote(msg.quote, msg.kind === "highlight");
      reply({ ok, reason: ok ? undefined : "quote_not_found" });
      return;
    }
    if (gate.removed && msg.type !== "resync") return;
    if (msg.type === "resync") reportTab();
    else if (msg.type === "speak" || msg.type === "dot" || msg.type === "cat_state") dispatch(msg);
  });

  // ---- drag, click, hide ----
  let drag = null;
  cat.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || e.composedPath().includes(close)) return;
    const r = wrap.getBoundingClientRect();
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, left: r.left, top: r.top, moved: false };
    cat.setPointerCapture(e.pointerId);
  });
  cat.addEventListener("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const dx = e.clientX - drag.x;
    const dy = e.clientY - drag.y;
    if (!drag.moved && Math.hypot(dx, dy) < 5) return;
    drag.moved = true;
    applyPos({ left: drag.left + dx, top: drag.top + dy });
  });
  cat.addEventListener("pointerup", (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const moved = drag.moved;
    drag = null;
    if (moved) {
      const r = wrap.getBoundingClientRect();
      chrome.storage.local.set({ [posKey]: { left: r.left, top: r.top } });
    } else {
      activate();
    }
  });
  cat.addEventListener("pointercancel", () => {
    drag = null;
  });
  cat.addEventListener("keydown", (e) => {
    if ((e.key === "Enter" || e.key === " ") && e.target === cat) {
      e.preventDefault();
      activate();
    } else if (e.key === "Escape" && state.name === "bubble") {
      dispatch({ type: "bubble_close" }); // a dot that waited behind the bubble comes out now
    }
  });

  function activate() {
    // Pressing a dot also lists its rows first in the panel, however many newer rows came since.
    const ids = state.name === "dot" ? [...state.ids] : [];
    if (state.name === "dot") dispatch({ type: "cat_click" });
    send({ type: "open_panel", ids });
  }

  close.addEventListener("click", async (e) => {
    e.stopPropagation();
    const got = await chrome.storage.local.get("hidden_sites");
    const list = Array.isArray(got.hidden_sites) ? got.hidden_sites : [];
    if (!list.includes(origin)) list.push(origin);
    await chrome.storage.local.set({ hidden_sites: list });
    hideCat();
  });

  function hideCat() {
    gate.remove();
    host.remove();
    reading.visibilityChanged();
    images.visibilityChanged();
    reportTab(); // reports visible: false from now on
  }

  function showCat() {
    if (host.isConnected) return;
    document.documentElement.appendChild(host);
    if (state.name === "bubble") gate.restore(state.utteranceId, state.ids);
    else gate.restore();
    reading.visibilityChanged();
    images.visibilityChanged();
    reportTab();
  }

  // The side panel's "다시 보이기" (or hiding from another tab) changes the list: follow it here.
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area !== "local" || !changes.hidden_sites) return;
    if (isHiddenSite(changes.hidden_sites.newValue)) hideCat();
    else showCat();
  });
  if (hiddenAtStart) gate.remove();

  render();
  reportTab();
})();
