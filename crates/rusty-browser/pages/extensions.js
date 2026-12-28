'use strict';
(() => {
  const rows = document.getElementById('rows');
  const message = document.getElementById('message');
  const form = document.getElementById('install');
  const input = document.getElementById('input');
  const notice = document.getElementById('notice');

  rusty.on('notice', (reply) => {
    notice.textContent = reply.text;
  });

  rusty.on('extensions', (reply) => {
    message.hidden = !reply.message;
    message.textContent = reply.message || '';
    rows.replaceChildren(...reply.rows.map((row) => {
      const toggle = rusty.el('input', { type: 'checkbox', checked: row.enabled, title: row.enabled ? 'Switch off' : 'Switch on' });
      toggle.setAttribute('aria-label', `${row.name} enabled`);
      toggle.addEventListener('change', () => {
        rusty.send({ cmd: 'setExtensionEnabled', id: row.id, enabled: toggle.checked });
      });
      const cells = [
        toggle,
        rusty.el('span', { className: 'name', textContent: row.name }),
        rusty.el('span', { className: 'time', textContent: row.version }),
        rusty.el('span', { className: 'url', textContent: row.id }),
      ];
      // AdNauseam is switched off, never removed (ADN-04).
      if (row.removable) {
        const remove = rusty.el('button', { type: 'button', textContent: 'Remove' });
        remove.addEventListener('click', () => rusty.send({ cmd: 'removeExtension', id: row.id }));
        cells.push(remove);
      }
      return rusty.el('li', { className: row.enabled ? '' : 'off' }, cells);
    }));
  });

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    rusty.send({ cmd: 'installExtension', input: input.value });
  });

  rusty.send({ cmd: 'listExtensions' });
})();
