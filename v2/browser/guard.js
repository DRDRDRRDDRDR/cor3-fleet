// Bind the next decision to one exact DOM sample. Consume even a failed attempt.
(() => {
  'use strict';
  const signature = ({ account, seq, taskbar, conversation }) =>
    JSON.stringify([account, seq, taskbar, conversation]);

  globalThis.fleetSample = (selectors, seq) => {
    const scope = { ...selectors };
    const frame = fleetCapture(scope, seq);
    const original = fleetReplyTarget(scope);
    const expected = signature(frame);
    const captured = frame.captured_ms;
    const account = frame.account;
    const started = performance.now();
    let consumed = false;
    function apply(result) {
      if (consumed) return false;
      consumed = true;
      const review = result?.review;
      const issue = review?.step?.issue;
      const option = review?.dialogue_reading?.matched;
      if (result?.account !== account || result?.seq !== seq || review?.status !== 'reviewed' ||
          review.map_reading !== 'locked' || review.decision !== 'await_change' ||
          !((issue === 'report_link' && option === 'link_option') ||
            (issue === 'acknowledge_map' && option === 'map_option'))) return false;
      if (!original || document.visibilityState !== 'visible' ||
          signature(fleetCapture(scope, seq)) !== expected || fleetReplyTarget(scope) !== original) return false;
      const age = Date.now() - captured;
      if (age < 0 || age > 5000 || performance.now() - started > 5000) return false;
      original.click();
      return true;
    }
    return { frame, apply };
  };
})();
