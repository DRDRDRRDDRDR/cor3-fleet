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

  function unique(root, selector) {
    const nodes = find(root, selector);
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
    // Nearby includes the item itself. A sibling-only lock must stay distinguishable.
    const lock = '[class*="lock" i], [data-component-name*="Lock"]';
    const items = Array.from(document.querySelectorAll('[data-component-name^="TabBarItem-"]'), item => ({
      name: item.getAttribute('data-component-name'),
      visible: visible(item),
      lockInside: !!item.querySelector(lock),
      lockNearby: !!item.parentElement?.querySelector(lock),
      ariaDisabled: !!item.closest(disabled),
      disabledClass: disabledClass(item),
    }));
    return { count: items.length, items };
  }

  function inspect(selectors) {
    const id = unique(document, selectors.account);
    const account = visible(id) ? id.textContent.trim() : '';
    const chat = unique(document, selectors.conversation);
    if (!chat) return { account, conversation: null, target: null };

    const contact = unique(chat, selectors.contact);
    const messages = find(chat, selectors.incoming);
    // Never fall back to a previous prompt when the latest one is obscured.
    const last = messages[messages.length - 1];
    const area = unique(chat, selectors.replies);
    const buttons = find(area, '[data-component-name="ChamferedButton"]');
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

  // Structural diagnostics only. Never return DOM nodes, page text or identifiers.
  globalThis.fleetCalibrate = selectors => {
    const sidebar = '[data-component-name="DialogCard"]';
    const chats = find(document, selectors.conversation);
    const chat = chats.length === 1 && !chats[0].closest(sidebar) ? chats[0] : null;
    const summarize = nodes => ({ count: nodes.length, visible: nodes.filter(visible).length });
    const scoped = selector => Array.from(find(chat, selector)).filter(n => !n.closest(sidebar));
    const incoming = scoped(selectors.incoming);
    const areas = scoped(selectors.replies);
    const buttons = Array.from(find(areas.length === 1 ? areas[0] : null,
      '[data-component-name="ChamferedButton"]')).filter(n => !n.closest(sidebar));
    return {
      account: summarize(Array.from(find(document, selectors.account))),
      conversations: summarize(Array.from(chats)),
      contact: summarize(scoped(selectors.contact)),
      incoming: summarize(incoming),
      sidebarIncoming: Array.from(find(chat, selectors.incoming)).filter(n => n.closest(sidebar)).length,
      latestVisible: visible(incoming.at(-1)),
      areas: summarize(areas),
      buttons: summarize(buttons),
    };
  };

  globalThis.fleetCapture = (selectors, seq) => {
    if (!Number.isSafeInteger(seq) || seq <= 0) throw new RangeError('Expected a positive safe integer seq');
    const captured_ms = Date.now();
    const { account, conversation } = inspect(selectors);
    return { account, seq, captured_ms, taskbar: taskbar(), conversation };
  };

  globalThis.fleetReplyTarget = selectors => inspect(selectors).target;
})();
