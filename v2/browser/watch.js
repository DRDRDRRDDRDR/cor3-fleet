// One collector per document. The caller supplies a trusted transport and route.
(() => {
  'use strict';
  let active;
  globalThis.fleetWatch = ({ selectors, account, next, send, onError, root = document, readOnly = false }) => {
    if (active || !account || !Number.isSafeInteger(next) || next < 1 ||
        typeof send !== 'function' || typeof onError !== 'function') {
      throw new Error('Invalid or concurrent collector');
    }
    const scope = { ...selectors };
    let scheduled = null, busy = false, dirty = false, generation = 0, previous, recheck;
    const observer = new MutationObserver(wake);
    const visible = () => document.visibilityState === 'visible';
    function wake() {
      if (active !== stop || !visible()) return;
      dirty = true;
      if (!busy && scheduled === null) scheduled = requestAnimationFrame(collect);
    }
    function invalidate() {
      generation++;
      if (scheduled !== null) cancelAnimationFrame(scheduled);
      scheduled = null;
      previous = undefined;
      recheck = undefined;
      if (visible()) wake();
    }
    function stop() {
      if (active !== stop) return;
      active = undefined;
      observer.disconnect();
      document.removeEventListener('visibilitychange', invalidate, true);
      window.removeEventListener('pagehide', stop, true);
      window.removeEventListener('resize', wake);
      document.removeEventListener('scroll', wake, true);
      invalidate();
    }
    async function collect() {
      scheduled = null;
      if (active !== stop || !visible()) return;
      busy = true;
      dirty = false;
      const epoch = generation;
      try {
        if (!Number.isSafeInteger(next)) throw new Error('Sequence exhausted');
        const sample = readOnly ? { frame: fleetCapture(scope, next) } : fleetSample(scope, next);
        const { frame } = sample;
        if (readOnly && frame.account !== account) throw new Error('Observation route changed');
        const key = JSON.stringify([frame.account, frame.taskbar, frame.conversation]);
        const repeated = key === previous;
        if (repeated && key !== recheck) return;
        recheck = undefined;
        previous = key;
        const seq = next++;
        const reply = await send(frame);
        if (active !== stop || epoch !== generation || !visible()) return;
        if (readOnly) return checkReceipt(reply, account, seq);
        if (reply?.seq !== seq || reply.account !== account || !reply.review) {
          throw new Error('Missing or misrouted review');
        }
        if (frame.account !== account || reply.review.status !== 'reviewed') return;
        if (reply.review.step?.prepared) {
          if (repeated) return;
          recheck = key;
          wake();
        } else if (reply.review.step?.issue) {
          sample.apply(reply);
        }
      } catch (error) {
        if (active === stop) {
          stop();
          onError(error);
        }
      } finally {
        busy = false;
        if (dirty) wake();
      }
    }
    observer.observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
    active = stop;
    document.addEventListener('visibilitychange', invalidate, true);
    window.addEventListener('pagehide', stop, true);
    window.addEventListener('resize', wake);
    document.addEventListener('scroll', wake, true);
    wake();
    return stop;
  };

  function checkReceipt(reply, account, seq) {
    if (reply?.mode !== 'observe' || reply.account !== account || reply.seq !== seq ||
        typeof reply.map !== 'string' || !reply.dialogue || reply.review || reply.step || reply.error) {
      throw new Error('Invalid observation receipt');
    }
  }

  // Dedicated MessagePort handed in by the trusted host, never a page-wide listener.
  globalThis.fleetObservePort = ({ port, selectors, account, ready, onError, timeoutMs = 5000 }) => {
    if (ready?.mode !== 'observe' || ready.account !== account || typeof onError !== 'function' ||
        !Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 5000) {
      throw new Error('Invalid observation channel');
    }
    let pending, timer, closed = false;
    function stop() {
      if (closed) return;
      closed = true;
      stopWatch();
      clearTimeout(timer);
      pending?.reject(new Error('Channel closed'));
      pending = undefined;
      window.removeEventListener('pagehide', stop, true);
      port.onmessage = port.onmessageerror = null;
      port.close();
    }
    function fail() {
      if (closed) return;
      stop();
      onError(new Error('Observation interrupted'));
    }
    const stopWatch = fleetWatch({ selectors, account, next: ready.next, readOnly: true, onError: fail,
      send: frame => new Promise((resolve, reject) => {
        pending = { resolve, reject, seq: frame.seq };
        timer = setTimeout(fail, timeoutMs);
        port.postMessage(frame);
      })
    });
    window.addEventListener('pagehide', stop, true);
    port.onmessageerror = fail;
    port.onmessage = ({ data }) => {
      if (!pending) return fail();
      try { checkReceipt(data, account, pending.seq); } catch { return fail(); }
      clearTimeout(timer);
      pending.resolve(data);
      pending = undefined;
    };
    return stop;
  };
})();
