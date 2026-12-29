'use strict';
// The shield widget (NOISE-23, NOISE-24). It only shows what the browser sends; every count is
// worked out in Rust.
(() => {
  const $ = (id) => document.getElementById(id);
  const time = new Intl.DateTimeFormat(undefined, { timeStyle: 'short' });
  const date = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });

  rusty.on('shield', (r) => {
    $('site').textContent = r.site;
    for (const span of ['page', 'today', 'all']) {
      $(`${span}-blocked`).textContent = r[span].blocked;
      $(`${span}-clicked`).textContent = r[span].clicked;
    }
    $('top-none').hidden = r.top.length > 0;
    $('top').replaceChildren(...r.top.map((t) => rusty.el('li', {}, [
      rusty.el('span', { className: 'url', textContent: t.host }),
      rusty.el('span', { className: 'count', textContent: t.count }),
    ])));
    const parts = [r.clicking ? 'Clicking on' : 'Clicking off', `${r.waiting} ${r.waiting === 1 ? 'ad' : 'ads'} waiting`];
    if (r.clicking && r.waiting && r.nextClickAt != null) parts.push(`next click ${time.format(new Date(r.nextClickAt))}`);
    parts.push(`${r.sitesDue} ${r.sitesDue === 1 ? 'site' : 'sites'} due for a revisit`);
    $('noise').textContent = parts.join(' · ');
    $('pause').checked = r.paused;
    $('click').checked = r.clicking;
    $('lists').replaceChildren(...r.lists.map((l) => rusty.el('li', {}, [
      rusty.el('span', { className: 'name', textContent: l.title }),
      rusty.el('span', { className: 'time', textContent: l.updatedAt ? date.format(new Date(l.updatedAt)) : 'not downloaded yet' }),
    ])));
  });
  // A changed setting is answered with the noise settings; show the widget again.
  rusty.on('noise', () => rusty.send({ cmd: 'getShield' }));

  $('pause').addEventListener('change', () => rusty.send({ cmd: 'togglePause' }));
  $('click').addEventListener('change', (e) => rusty.send({ cmd: 'setNoise', key: 'click', value: String(e.target.checked) }));
  for (const page of ['vault', 'settings']) {
    $(`open-${page}`).addEventListener('click', (e) => {
      e.preventDefault();
      rusty.send({ cmd: 'openFromWidget', page });
    });
  }
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') rusty.send({ cmd: 'closeWidget' });
  });
  rusty.send({ cmd: 'getShield' });
})();
