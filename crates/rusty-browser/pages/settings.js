'use strict';
(() => {
  const form = document.getElementById('form');
  const suspend = document.getElementById('suspend');
  const discard = document.getElementById('discard');
  const result = document.getElementById('result');

  rusty.on('settings', (reply) => {
    suspend.value = String(reply.suspend);
    discard.value = String(reply.discard);
    result.className = reply.error ? 'error' : '';
    result.textContent = reply.error || (reply.saved ? 'Saved' : '');
  });

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    rusty.send({ cmd: 'saveSettings', suspend: suspend.value, discard: discard.value });
  });

  const lists = document.getElementById('lists');
  const engine = document.getElementById('engine');
  const add = document.getElementById('add');
  const url = document.getElementById('url');
  const added = document.getElementById('added');
  const update = document.getElementById('update');
  const warning = document.getElementById('warning');
  const adnauseam = document.getElementById('adnauseam');
  update.addEventListener('click', () => rusty.send({ cmd: 'updateFilterLists' }));

  const updated = (ms) => (ms ? `Updated ${new Date(ms).toLocaleString()}` : 'Not downloaded yet');

  rusty.on('filterLists', (reply) => {
    engine.textContent = `Filter engine: ${reply.engineMb} MB${reply.updating ? ' (updating…)' : ''}`;
    update.disabled = reply.updating;
    warning.textContent = reply.warning || '';
    adnauseam.textContent = reply.adnauseam || '';
    added.className = reply.error ? 'error' : '';
    added.textContent = reply.error || '';
    if (!reply.error && add.dataset.sent) url.value = '';
    delete add.dataset.sent;
    lists.replaceChildren(...reply.rows.map((row) => {
      const details = row.rules === null ? updated(0) : `${row.rules.toLocaleString()} rules · ${updated(row.updatedAt)}`;
      const parts = [
        rusty.el('span', { className: 'name', textContent: row.title }),
        rusty.el('span', { className: 'url', textContent: row.url, title: row.url }),
        rusty.el('span', { className: 'time', textContent: details }),
      ];
      if (row.error) parts.push(rusty.el('span', { className: 'error', textContent: row.error }));
      const toggle = rusty.el('input', { type: 'checkbox', checked: row.enabled, title: row.enabled ? 'Switch off' : 'Switch on' });
      toggle.setAttribute('aria-label', `${row.title} enabled`);
      toggle.addEventListener('change', () => {
        rusty.send({ cmd: 'setFilterListEnabled', url: row.url, enabled: toggle.checked });
      });
      parts.unshift(toggle);
      if (!row.default) {
        const remove = rusty.el('button', { type: 'button', textContent: 'Remove' });
        remove.addEventListener('click', () => rusty.send({ cmd: 'removeFilterList', url: row.url }));
        parts.push(remove);
      }
      return rusty.el('li', { className: row.enabled ? '' : 'off' }, parts);
    }));
  });

  add.addEventListener('submit', (event) => {
    event.preventDefault();
    add.dataset.sent = '1';
    rusty.send({ cmd: 'addFilterList', url: url.value });
  });

  // Ad noise: each change applies at once; a refused value shows why and the kept one returns
  // (NOISE-17).
  const noise = document.getElementById('noise');
  const noiseResult = document.getElementById('noise-result');
  const field = (key) => noise.querySelector(`[data-key="${key}"]`);
  rusty.on('noise', (reply) => {
    const s = reply.settings;
    field('click').checked = s.click;
    field('interval').value = String(s.interval_secs);
    field('share').value = String(s.share_percent);
    if (document.activeElement !== field('never')) field('never').value = s.never_click.join('\n');
    field('revisit').checked = s.revisit;
    field('days').value = String(s.revisit_every_days);
    field('revisitPage').value = s.revisit_page;
    field('revisitSecs').value = String(s.revisit_secs);
    field('idle').checked = s.idle_only;
    noiseResult.className = reply.error ? 'error' : '';
    noiseResult.textContent = reply.error || '';
  });
  noise.addEventListener('change', (event) => {
    const input = event.target;
    if (!input.dataset.key) return;
    const value = input.type === 'checkbox' ? String(input.checked) : input.value;
    rusty.send({ cmd: 'setNoise', key: input.dataset.key, value });
  });

  rusty.send({ cmd: 'getSettings' });
  rusty.send({ cmd: 'listFilters' });
  rusty.send({ cmd: 'getNoise' });
})();
