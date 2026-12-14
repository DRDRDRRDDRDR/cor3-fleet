// Synthetic page only, injected into a new blank tab by tests/browser.rs.
(() => {
  const selectors = { account: '.id', conversation: 'article', contact: '.contact',
    incoming: '.incoming', replies: 'section' };
  const get = s => document.querySelector(s);
  let sample, clicks;
  document.addEventListener('click', () => clicks++, true);
  globalThis.resetScene = account => {
    clicks = 0;
    document.body.innerHTML = `
      <div class="id"></div>
      <nav><button data-component-name="TabBarItem-NETWORK_MAP">Map<i class="LockIcon"></i></button></nav>
      <article>
        <div class="contact">Aurana</div>
        <div class="incoming">Did you check that link that was in the file?</div>
        <section><button data-component-name="ChamferedButton">Yes, it leads to some sort of a server but seems to be corrupt</button></section>
      </article>`;
    get('.id').textContent = account;
    get('section').addEventListener('click', () => {
      if (clicks === 1) {
        get('.incoming').textContent = "I'm adding a NETWORK MAP to your system. Find the server RM7-E1L2CT";
        get('section button').textContent = "I'll take a look and see what I can find.";
      } else if (clicks === 2) {
        get('i').remove();
        get('section').remove();
      }
    });
  };
  // The test transport can receive frames and answer them, never request a sample.
  globalThis.startWatch = account => {
    resetScene(account);
    let respond, publish, pending, sent = 0, errors = 0;
    const arm = () => { pending = new Promise(resolve => { publish = resolve; }); };
    arm();
    const stop = fleetWatch({ selectors, account, next: 1,
      send: frame => new Promise(resolve => {
        sent++;
        respond = resolve;
        publish(frame);
      }),
      onError: () => errors++
    });
    globalThis.receiveFrame = () => pending;
    globalThis.answerFrame = (reply, fault) => {
      arm();
      if (fault === 'stop') stop();
      if (fault === 'pagehide') window.dispatchEvent(new Event('pagehide'));
      if (fault === 'misroute') reply.account = 'other';
      if (fault === 'repeat') reply.review.step = { prepared: 'report_link' };
      respond(reply);
    };
    globalThis.finishWatch = async () => {
      const tick = () => new Promise(resolve => requestAnimationFrame(resolve));
      await tick();
      for (let i = 0; i < 50; i++) document.body.dataset.noise = i;
      await tick();
      await tick();
      stop();
      return { sent, clicks, errors };
    };
  };
  globalThis.observe = async seq => {
    await new Promise(resolve => requestAnimationFrame(resolve));
    sample = fleetSample(selectors, seq);
    return sample.frame;
  };
  globalThis.deliver = (response, fault) => {
    const button = get('section button');
    const account = get('.id').textContent;
    if (fault === 'switch') get('.id').textContent = 'other';
    if (fault === 'replace') button.replaceWith(button.cloneNode(true));
    if (fault === 'visibility') document.dispatchEvent(new Event('visibilitychange'));
    if (fault === 'pagehide') window.dispatchEvent(new Event('pagehide'));
    if (fault === 'superseded') fleetSample(selectors, sample.frame.seq + 1);
    const clock = Date.now;
    let clicked;
    try {
      if (fault === 'expired') Date.now = () => sample.frame.captured_ms + 5001;
      clicked = sample.apply(response);
    } finally {
      if (fault === 'expired') Date.now = clock;
      get('.id').textContent = account;
      if (fault === 'replace') get('section button').replaceWith(button);
    }
    return { clicked, replay: sample.apply(response), clicks };
  };
})();
