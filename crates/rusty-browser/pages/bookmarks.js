'use strict';
(() => {
  const rows = document.getElementById('rows');
  const message = document.getElementById('message');

  rusty.on('bookmarks', (reply) => {
    message.hidden = !reply.message;
    message.textContent = reply.message || '';
    rows.replaceChildren(...reply.rows.map((row) => {
      const remove = rusty.el('button', { type: 'button', textContent: 'Delete', title: 'Delete bookmark' });
      remove.addEventListener('click', () => rusty.send({ cmd: 'removeBookmark', url: row.url }));
      return rusty.el('li', {}, [
        rusty.el('a', { href: row.url, textContent: row.title || row.url }),
        rusty.el('span', { className: 'url', textContent: row.url }),
        remove,
      ]);
    }));
  });

  rusty.send({ cmd: 'listBookmarks' });
})();
