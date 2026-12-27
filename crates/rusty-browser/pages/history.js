'use strict';
(() => {
  const search = document.getElementById('search');
  const rows = document.getElementById('rows');
  const message = document.getElementById('message');
  const when = new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' });

  const query = () => rusty.send({ cmd: 'queryHistory', text: search.value });

  rusty.on('history', (reply) => {
    if (reply.text !== search.value) return; // a newer query is on its way
    message.hidden = !reply.message;
    message.textContent = reply.message || '';
    rows.replaceChildren(...reply.rows.map((row) => rusty.el('li', {}, [
      rusty.el('span', { className: 'time', textContent: when.format(new Date(row.last_visit)) }),
      rusty.el('a', { href: row.url, textContent: row.title || row.url }),
      rusty.el('span', { className: 'url', textContent: row.url }),
    ])));
  });

  search.addEventListener('input', query);
  document.getElementById('clear').addEventListener('click', () => {
    if (!confirm('Clear all browsing history?')) return;
    search.value = '';
    rusty.send({ cmd: 'clearHistory' });
  });
  query();
})();
