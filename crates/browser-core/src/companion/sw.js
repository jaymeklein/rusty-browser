// Rusty ad blocker: inserts the hiding rules a page needs as a user stylesheet, which the
// page cannot read (FLT-18, FLT-19). The tables are loaded once per worker start.
let data;
const load = () => (data ??= fetch(chrome.runtime.getURL('data.json')).then((r) => r.json()));
const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
// In the revisit environment, ads stay visible so a revisit can click them; their selectors
// still go back to the page, which collects the links behind them (NOISE-28).
let shows;
const show = () =>
  (shows ??= fetch(chrome.runtime.getURL('noise.json'), { cache: 'no-store' })
    .then((r) => r.json())
    .then((n) => n.show === true, () => false));
// The most specific key: the longest host suffix, then an entity (`name.*`).
const lookup = (keys, host) => {
  const labels = host.split('.');
  for (let i = 0; i < labels.length; i++) {
    const k = labels.slice(i).join('.');
    if (own(keys, k)) return keys[k];
  }
  for (let i = 0; i < labels.length; i++) {
    for (let j = labels.length - 1; j > i; j--) {
      const k = labels.slice(i, j).join('.') + '.*';
      if (own(keys, k)) return keys[k];
    }
  }
  return {};
};
const hostOf = (sender) => {
  for (const u of [sender.origin, sender.url]) {
    try {
      const h = new URL(u).hostname;
      if (h) return h;
    } catch (e) {}
  }
  return '';
};
// Ad noise: post the ads a page's hidden elements link to, to the shell's loopback channel,
// with the secret from noise.json, which the shell rewrites at each start (NOISE-01, NOISE-04).
const post = (page, ads) => {
  fetch(chrome.runtime.getURL('noise.json'), { cache: 'no-store' })
    .then((r) => r.json())
    .then((n) =>
      fetch('http://127.0.0.1:' + n.port + '/ads', {
        method: 'POST',
        headers: { 'X-Rusty-Noise': n.token, 'Content-Type': 'application/json' },
        body: JSON.stringify({ page, ads }),
      }),
    )
    .catch(() => {});
};
chrome.runtime.onMessage.addListener((m, sender, reply) => {
  if (!sender.tab || sender.frameId === undefined || !m) return;
  // The tab's top-level page, also for ads in its frames.
  if (Array.isArray(m.ads)) {
    if (m.ads.length && sender.tab.url) {
      const ads = m.ads.slice(0, 50);
      if (typeof m.frame === 'string') for (const a of ads) a.frame = m.frame;
      post(sender.tab.url, ads);
    }
    return;
  }
  Promise.all([load(), show()]).then(([d, shown]) => {
    const k = lookup(d.keys, hostOf(sender));
    const except = new Set(k.x || []);
    const out = [];
    if (m.first) out.push(...(k.s || []));
    if (!k.g) {
      const add = (list) => {
        for (const s of list || []) if (!except.has(s)) out.push(s);
      };
      if (m.first) add(d.misc);
      for (const c of m.c || []) if (own(d.cls, c)) add(d.cls[c]);
      for (const i of m.i || []) if (own(d.ids, i)) add(d.ids[i]);
    }
    if (!out.length) return reply([]);
    if (shown) return reply(out);
    chrome.scripting
      .insertCSS({
        target: { tabId: sender.tab.id, frameIds: [sender.frameId] },
        css: out.map((s) => s + ' { display: none !important; }').join('\n'),
        origin: 'USER',
      })
      // The page script looks for ads behind what was hidden.
      .then(() => reply(out), () => reply([]));
  });
  return true;
});
