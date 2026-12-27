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
  const send = (first) => {
    if (!first && !c.length && !i.length) return;
    chrome.runtime.sendMessage({ first, c, i }).catch(() => {});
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
  }).observe(document, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['class', 'id'],
  });
})();
