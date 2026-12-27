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

  rusty.send({ cmd: 'getSettings' });
})();
