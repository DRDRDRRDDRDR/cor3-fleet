// One collector per document. The caller supplies a trusted transport and route.
(() => {
  'use strict';
  let active;
  globalThis.fleetWatch = ({ selectors, account, next, send, onError, root = document }) => {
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
        const sample = fleetSample(scope, next);
        const { frame } = sample;
        const key = JSON.stringify([frame.account, frame.taskbar, frame.conversation]);
        const repeated = key === previous;
        if (repeated && key !== recheck) return;
        recheck = undefined;
        previous = key;
        const seq = next++;
        const reply = await send(frame);
        if (active !== stop || epoch !== generation || !visible()) return;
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
})();
