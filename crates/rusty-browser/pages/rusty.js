// The bridge between internal pages and the browser. Pages only render what the browser
// sends; every rule (search, sorting, validation) runs in Rust.
'use strict';
window.rusty = {
  handlers: {},
  send(command) {
    window.ipc.postMessage(JSON.stringify(command));
  },
  on(kind, handler) {
    this.handlers[kind] = handler;
  },
  receive(json) {
    const message = JSON.parse(json);
    const handler = this.handlers[message.kind];
    if (handler) handler(message);
  },
  el(tag, props, children) {
    const node = document.createElement(tag);
    Object.assign(node, props || {});
    for (const child of children || []) node.append(child);
    return node;
  },
};
