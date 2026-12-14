(() => {
  'use strict';

  function find(root, selector) {
    if (!root || typeof selector !== 'string' || !selector.trim()) return [];
    try {
      return root.querySelectorAll(selector);
    } catch (error) {
      if (error.name === 'SyntaxError') return [];
      throw error;
    }
  }

  function unique(nodes) {
    return nodes.length === 1 ? nodes[0] : null;
  }

  // checkVisibility alone does not detect clipping, off-screen boxes or overlays.
  function visible(node) {
    if (!node || node.closest('[hidden], [aria-hidden="true" i]') ||
        !node.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true })) {
      return false;
    }
    const r = node.getBoundingClientRect();
    if (r.width <= 1 || r.height <= 1) return false;
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return node.contains(hit);
  }

  const disabledClass = node => /disabled|locked|inactive/i.test(node.getAttribute('class') || '');
  const disabled = ':disabled, [disabled], [aria-disabled="true" i], [inert]';

  function enabled(button) {
    if (button.closest(disabled) || button.querySelector(disabled) ||
        getComputedStyle(button).pointerEvents === 'none') return false;
    for (let node = button; node; node = node.parentElement) {
      if (disabledClass(node)) return false;
    }
    return true;
  }

  function taskbar() {
    // Require a known marker inside. Ambiguous substrings (block, unlocked)
    // are only nearby evidence, so they cannot establish either map state.
    const lock = '.LockIcon, .IconLock, [data-component-name="IconLock"], [data-component-name="LockIcon"]';
    const possibleLock = '[class*="lock" i], [data-component-name*="lock" i]';
    const items = Array.from(document.querySelectorAll('[data-component-name^="TabBarItem-"]'), item => ({
      name: item.getAttribute('data-component-name'),
      visible: visible(item),
      lockInside: !!item.querySelector(lock),
      lockNearby: !!(item.parentElement?.matches(possibleLock) || item.parentElement?.querySelector(possibleLock)),
      ariaDisabled: !!item.closest(disabled),
      disabledClass: disabledClass(item),
    }));
    return { count: items.length, items };
  }

  const sidebar = '[data-component-name="DialogCard"]';
  const outside = node => !node.closest(sidebar);
  const summarize = nodes => ({ count: nodes.length, visible: nodes.filter(visible).length });

  // First pass before account, contact and incoming-message selectors are known.
  // Count structural candidates only. Never inspect their text or infer direction.
  globalThis.fleetSurvey = () => {
    const component = name => `[data-component-name="${name}"]`;
    const all = (root, name) => Array.from(find(root, component(name)));
    function nestedCount(nodes, parents, name) {
      const candidates = new Set(parents);
      const selector = component(name);
      return nodes.filter(node => candidates.has(node.closest(selector))).length;
    }
    const apps = all(document, 'Application-MESSENGER');
    const app = unique(apps);
    const result = {
      foreground: document.visibilityState === 'visible',
      overview: summarize(all(document, 'AccountOverview').filter(outside)),
      messenger: summarize(apps),
      map: summarize(all(document, 'TabBarItem-NETWORK_MAP')),
      scope: null,
    };
    if (!result.foreground || !app || !outside(app) || !result.messenger.visible) return result;

    const scoped = name => all(app, name).filter(outside);
    const messages = all(app, 'Message');
    const body = messages.filter(outside);
    const contents = scoped('MessageContent');
    const lists = scoped('MessageTemplatesList');
    const list = unique(lists);
    const items = all(list, 'MessageTemplatesItem').filter(outside);
    const buttons = all(list, 'ChamferedButton').filter(outside);
    result.scope = {
      cards: all(app, 'DialogCard').length,
      sidebarMessages: messages.length - body.length,
      messages: summarize(body),
      contents: summarize(contents),
      inMessage: nestedCount(contents, body, 'Message'),
      lists: summarize(lists),
      replies: list ? {
        items: summarize(items),
        buttons: summarize(buttons),
        inItem: nestedCount(buttons, items, 'MessageTemplatesItem'),
      } : null,
    };
    return result;
  };

  function locate(selectors) {
    const accounts = Array.from(find(document, selectors.account)).filter(outside);
    const chats = Array.from(find(document, selectors.conversation));
    const chat = chats.length === 1 && outside(chats[0]) ? chats[0] : null;
    const scoped = selector => Array.from(find(chat, selector)).filter(outside);
    const contacts = scoped(selectors.contact);
    const messages = Array.from(find(chat, selectors.incoming));
    const incoming = messages.filter(outside);
    const areas = scoped(selectors.replies);
    const buttons = Array.from(find(unique(areas), '[data-component-name="ChamferedButton"]')).filter(outside);
    return { accounts, chats, chat, contacts, incoming, areas, buttons,
      sidebarIncoming: messages.length - incoming.length };
  }

  function inspect(selectors) {
    const { accounts, chat, contacts, incoming, buttons } = locate(selectors);
    const id = unique(accounts);
    const account = visible(id) ? id.textContent.trim() : '';
    if (!chat) return { account, conversation: null, target: null };

    const contact = unique(contacts);
    // Never fall back to a previous prompt when the latest one is obscured.
    const last = incoming.at(-1);
    const replies = Array.from(buttons, button => ({
      component: 'ChamferedButton',
      visible: visible(button),
      enabled: enabled(button),
      text: button.innerText.trim(),
    }));
    const conversation = {
      contact: visible(contact) ? contact.innerText.trim() : '',
      foreground: visible(chat),
      last_incoming: visible(last) ? last.innerText.trim() : '',
      replies,
    };
    // Match ui.rs cardinality before considering availability, even for hidden duplicates.
    const usable = account && conversation.foreground && conversation.contact &&
      conversation.last_incoming && replies.length === 1 && replies[0].visible &&
      replies[0].enabled && replies[0].text;
    return { account, conversation, target: usable ? buttons[0] : null };
  }

  // Read-only diagnostics. Never return DOM nodes, page text or identifiers.
  function calibrate({ accounts, chats, chat, contacts, incoming, sidebarIncoming, areas, buttons }) {
    const contact = unique(contacts);
    const foreground = document.visibilityState === 'visible';
    const label = foreground && visible(chat) && visible(contact) ? contact.innerText?.trim() : '';
    const maps = taskbar().items.filter(item => item.name === 'TabBarItem-NETWORK_MAP');
    const map = unique(maps);
    let mapLocked = null;
    if (foreground && map?.visible && map.lockInside === map.lockNearby &&
        (map.lockInside || (!map.ariaDisabled && !map.disabledClass))) {
      mapLocked = map.lockInside;
    }
    return {
      targetContact: label ? label === 'Aurana' : null,
      mapCount: maps.length,
      mapLocked,
      account: summarize(accounts),
      conversations: summarize(chats),
      contact: summarize(contacts),
      incoming: summarize(incoming),
      sidebarIncoming,
      latestVisible: visible(incoming.at(-1)),
      areas: summarize(areas),
      buttons: summarize(buttons),
    };
  }

  globalThis.fleetCalibrate = selectors => calibrate(locate(selectors));

  // One comparison per document context. Only the closure sees the identity.
  globalThis.fleetMapCheck = selectors => {
    const scope = { ...selectors };
    const lifetime = new AbortController();
    const { signal } = lifetime;
    let identity = '', lastTime = 0, seq = 0;
    function stop() {
      identity = '';
      lifetime.abort();
    }
    document.addEventListener('visibilitychange', stop, { signal, capture: true });
    window.addEventListener('pagehide', stop, { signal, capture: true });

    function read() {
      if (signal.aborted) return null;
      const captured_ms = Date.now();
      const nodes = locate(scope);
      const id = unique(nodes.accounts);
      const account = visible(id) ? id.innerText?.trim() : '';
      const { targetContact, mapLocked } = calibrate(nodes);
      const sameAccount = !account || !identity ? null : identity === account;
      const valid = account && account === id.textContent.trim() && sameAccount !== false &&
        targetContact === true && mapLocked !== null && captured_ms > lastTime;
      // Require a locked baseline and two consecutive clear readings.
      const pending = !!valid && ((seq === 0 && mapLocked) || (seq === 1 && !mapLocked));
      const unlockObserved = !valid || pending ? null : seq === 2 && !mapLocked;
      if (pending) identity = account;
      else stop();
      lastTime = captured_ms;
      return { seq: ++seq, captured_ms, sameAccount, targetContact, mapLocked,
        pending, unlockObserved };
    }
    return { read, stop };
  };

  // Keep one comparison inside one awaited call, including the paint between
  // the two clear frames. DOM events wake it; the timer only bounds its lifetime.
  globalThis.fleetObserveMap = async (selectors, timeoutMs = 15000) => {
    if (!Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 15000) {
      throw new RangeError('Expected a timeout of 1 to 15000 ms');
    }
    const deadline = performance.now() + timeoutMs;
    const scope = { ...selectors };
    const mapSelector = '[data-component-name="TabBarItem-NETWORK_MAP"]';
    function anchors() {
      const { accounts, chat, contacts } = locate(scope);
      return [unique(accounts), chat, unique(contacts), unique(find(document, mapSelector))];
    }
    const bound = anchors();
    const [id, chat, contact, map] = bound;
    const check = fleetMapCheck(scope);
    const frames = [];
    const lifetime = new AbortController();
    const options = { signal: lifetime.signal, capture: true };
    let observer, timer, scheduled = null;
    try {
      const first = check.read();
      if (first) frames.push(first);
      if (!first?.pending) return { frames, timedOut: false, unlockObserved: first?.unlockObserved ?? null };

      return await new Promise(resolve => {
        const finish = (unlockObserved = null, timedOut = false) => resolve({ frames, timedOut, unlockObserved });
        const expire = () => finish(null, true);
        const invalidate = () => finish();
        function sample() {
          scheduled = null;
          if (performance.now() >= deadline) return expire();
          if (anchors().some((node, i) => node !== bound[i])) return invalidate();
          const frame = check.read();
          if (!frame) return invalidate();
          if (performance.now() >= deadline) return expire();
          frames.push(frame);
          if (!frame.pending) return finish(frame.unlockObserved);
          scheduled = requestAnimationFrame(sample);
        }

        // Reject even a switch and restoration within the same mutation batch.
        observer = new MutationObserver(records => {
          let changed = false;
          for (const record of records) {
            if (id.contains(record.target) || contact.contains(record.target) ||
                (record.type === 'attributes' && record.target === chat)) return invalidate();
            for (const removed of record.removedNodes) {
              if (bound.some(node => removed.contains(node))) return invalidate();
            }
            if (map.contains(record.target) || record.target === map.parentElement) changed = true;
          }
          if (!changed) return;
          if (frames.length === 2) return invalidate();
          if (scheduled !== null) return;
          const state = calibrate(locate(scope)).mapLocked;
          if (state === null) return invalidate();
          if (state === false) scheduled = requestAnimationFrame(sample);
        });
        observer.observe(document, { subtree: true, childList: true });
        for (const node of [id, contact]) {
          observer.observe(node, { subtree: true, characterData: true, attributes: true });
        }
        observer.observe(chat, { attributes: true });
        observer.observe(map.parentElement, { attributes: true, attributeFilter: ['class', 'data-component-name'] });
        observer.observe(map, { subtree: true, attributes: true,
          attributeFilter: ['class', 'data-component-name', 'disabled', 'aria-disabled', 'inert'] });
        document.addEventListener('visibilitychange', invalidate, options);
        window.addEventListener('pagehide', invalidate, options);
        timer = setTimeout(expire, Math.max(0, deadline - performance.now()));
      });
    } finally {
      check.stop();
      lifetime.abort();
      observer?.disconnect();
      clearTimeout(timer);
      if (scheduled !== null) cancelAnimationFrame(scheduled);
    }
  };

  globalThis.fleetCapture = (selectors, seq) => {
    if (!Number.isSafeInteger(seq) || seq <= 0) throw new RangeError('Expected a positive safe integer seq');
    const captured_ms = Date.now();
    const { account, conversation } = inspect(selectors);
    return { account, seq, captured_ms, taskbar: taskbar(), conversation };
  };

  globalThis.fleetReplyTarget = selectors => inspect(selectors).target;
})();
