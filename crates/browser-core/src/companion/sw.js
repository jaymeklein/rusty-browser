// Rusty ad blocker: inserts the hiding rules a page needs as a user stylesheet, which the
// page cannot read (FLT-18, FLT-19). The tables are loaded once per worker start.
let data;
const load = () => (data ??= fetch(chrome.runtime.getURL('data.json')).then((r) => r.json()));
const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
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
chrome.runtime.onMessage.addListener((m, sender) => {
  if (!sender.tab || sender.frameId === undefined || !m) return;
  load().then((d) => {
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
    if (!out.length) return;
    chrome.scripting
      .insertCSS({
        target: { tabId: sender.tab.id, frameIds: [sender.frameId] },
        css: out.map((s) => s + ' { display: none !important; }').join('\n'),
        origin: 'USER',
      })
      .catch(() => {});
  });
});
