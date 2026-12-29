// Rusty ad blocker: runs in the extension's own world, so the page sees nothing of it. It
// tells the worker which class and id names the page uses, as elements appear (FLT-18).
(() => {
  const seenC = new Set();
  const seenI = new Set();
  let c = [];
  let i = [];
  const add = (el) => {
    if (el.nodeType !== 1) return;
    if (el.id && !seenI.has(el.id)) {
      seenI.add(el.id);
      i.push(el.id);
    }
    for (const n of el.classList) {
      if (!seenC.has(n)) {
        seenC.add(n);
        c.push(n);
      }
    }
  };
  const scan = (el) => {
    add(el);
    if (el.querySelectorAll) for (const d of el.querySelectorAll('[class],[id]')) add(d);
  };
  // Ad noise: the selectors the worker hid here, and the ads already sent (NOISE-01).
  const hidden = new Set();
  const sent = new WeakSet();
  const links = new Set();
  let timer = 0;
  const collect = () => {
    timer = 0;
    const ads = [];
    for (const s of hidden) {
      let found;
      try {
        found = document.querySelectorAll(s);
      } catch (e) {
        continue;
      }
      for (const el of found) {
        if (sent.has(el) || ads.length >= 50) continue;
        const a = el.closest('a[href]') || el.querySelector('a[href]');
        // No link yet: looked at again on a later pass.
        if (!a || !/^https?:/.test(a.href)) continue;
        sent.add(el);
        if (links.has(a.href)) continue;
        links.add(a.href);
        const text = (el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 200);
        const img = el.tagName === 'IMG' ? el : el.querySelector('img');
        ads.push(text ? { link: a.href, text } : { link: a.href, image: img ? img.currentSrc || img.src : null });
      }
    }
    if (ads.length) chrome.runtime.sendMessage({ ads }).catch(() => {});
  };
  const later = () => {
    if (hidden.size && !timer) timer = setTimeout(collect, 1000);
  };
  const send = (first) => {
    if (!first && !c.length && !i.length) return;
    chrome.runtime
      .sendMessage({ first, c, i })
      .then((out) => {
        if (!Array.isArray(out) || !out.length) return;
        for (const s of out) hidden.add(s);
        collect();
      })
      .catch(() => {});
    c = [];
    i = [];
  };
  if (document.documentElement) scan(document.documentElement);
  send(true);
  new MutationObserver((records) => {
    for (const r of records) {
      if (r.type === 'attributes') add(r.target);
      else for (const n of r.addedNodes) scan(n);
    }
    send(false);
    later();
  }).observe(document, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['class', 'id'],
  });
})();
