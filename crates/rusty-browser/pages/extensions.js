'use strict';
(() => {
  const form = document.getElementById('install');
  const input = document.getElementById('input');
  const notice = document.getElementById('notice');

  rusty.on('notice', (reply) => {
    notice.textContent = reply.text;
  });

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    rusty.send({ cmd: 'installExtension', input: input.value });
  });

  input.focus();
})();
