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
        // Every link of the box: a widget holds several ads, and its first link is often
        // the network's "What is this?" disclosure, which the shell drops (NOISE-25).
        const up = el.closest('a[href]');
        const all = (up ? [up] : [...el.querySelectorAll('a[href]')]).filter((a) => /^https?:/.test(a.href));
        // No link yet: looked at again on a later pass.
        if (!all.length) continue;
        sent.add(el);
        for (const a of all.slice(0, 20)) {
          if (links.has(a.href) || ads.length >= 50) continue;
          links.add(a.href);
          const own = up ? el : a;
          const text = (own.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 200);
          const img = own.tagName === 'IMG' ? own : own.querySelector('img');
          ads.push(text ? { link: a.href, text } : { link: a.href, image: img ? img.currentSrc || img.src : null });
        }
      }
    }
    if (ads.length) chrome.runtime.sendMessage({ ads }).catch(() => {});
  };
  // Ads in frames (NOISE-25): in a subframe, its cross-site links, each once, with the
  // frame's address; the shell files them only for a revisit, and only for ad frames.
  const sub = window !== window.top;
  const frame = () => {
    // A frame an ad tag wrote into from the page has no address of its own (it shows the
    // page's): its ads are found by their link instead (NOISE-28).
    try {
      if (window.frameElement) return '';
    } catch (e) {}
    const own = location.href;
    if (/^https?:/.test(own)) return own;
    const up = location.ancestorOrigins;
    return up && up.length ? up[0] + '/' : '';
  };
  let host = '';
  try {
    host = new URL(frame()).hostname;
  } catch (e) {}
  const tail = (h) => h.split('.').slice(-2).join('.');
  let framed = 0;
  const collectFrame = () => {
    const ads = [];
    for (const a of document.querySelectorAll('a[href]')) {
      if (framed >= 20 || ads.length >= 20) break;
      if (!/^https?:/.test(a.href) || links.has(a.href)) continue;
      let to = '';
      try {
        to = new URL(a.href).hostname;
      } catch (e) {
        continue;
      }
      if (host && tail(to) === tail(host)) continue;
      links.add(a.href);
      framed++;
      const text = (a.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 200);
      const img = a.querySelector('img');
      ads.push(text ? { link: a.href, text } : { link: a.href, image: img ? img.currentSrc || img.src : null });
    }
    const at = frame();
    if (ads.length) chrome.runtime.sendMessage(at ? { ads, frame: at } : { ads }).catch(() => {});
  };
  const later = () => {
    if ((hidden.size || sub) && !timer)
      timer = setTimeout(() => {
        collect();
        if (sub) collectFrame();
      }, 1000);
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
  if (sub) later();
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
