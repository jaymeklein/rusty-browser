'use strict';
(() => {
  const totals = document.getElementById('totals');
  const rows = document.getElementById('rows');
  const message = document.getElementById('message');
  const maps = ['map-networks', 'map-calendar', 'map-sites'].map((id) => document.getElementById(id));
  const when = new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' });

  rusty.on('vault', (reply) => {
    totals.textContent = `${reply.clicked} ${reply.clicked === 1 ? 'ad' : 'ads'} clicked on ${reply.sites} ${reply.sites === 1 ? 'site' : 'sites'}`;
    reply.maps.forEach((text, i) => { maps[i].textContent = text; });
    message.hidden = reply.rows.length > 0;
    rows.replaceChildren(...reply.rows.map((row) => {
      const state = row.clickedAt ? `clicked ${when.format(new Date(row.clickedAt))}` : row.state;
      // Links are shown as text, never opened from here: no request reaches an ad server.
      return rusty.el('li', {}, [
        rusty.el('span', { className: 'time', textContent: when.format(new Date(row.foundAt)) }),
        rusty.el('span', { className: 'name', textContent: row.site }),
        rusty.el('span', { textContent: row.text || row.image || '' }),
        rusty.el('span', { className: 'url', textContent: row.link, title: row.link }),
        rusty.el('span', { className: 'state', textContent: state }),
      ]);
    }));
  });

  document.getElementById('clear').addEventListener('click', () => rusty.send({ cmd: 'clearVault' }));
  rusty.send({ cmd: 'getVault' });
})();
