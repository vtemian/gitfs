import assert from 'node:assert/strict';
import test from 'node:test';
import { observeActions } from './static/actions.mjs';

function fixture(pathname) {
  const events = [];
  const controls = new Map();
  observeActions({
    location: { pathname },
    querySelectorAll(selector) {
      const control = {
        addEventListener(type, handler) { controls.set(selector, { type, handler }); },
        removeEventListener() { controls.delete(selector); },
      };
      return [control];
    },
  }, (...args) => events.push(args));
  return { events, controls };
}

test('mount animations and programmatic edits do not count as demo input', () => {
  const { events, controls } = fixture('/');
  const editor = controls.get('#editor');
  assert.equal(editor.type, 'input');
  assert.ok(!controls.has('#run'));
  editor.handler({ isTrusted: false });
  assert.deepEqual(events, []);
  editor.handler({ isTrusted: true, data: 'private note' });
  assert.deepEqual(events, [['demo_first_edit']]);
  assert.ok(!controls.has('#editor'));
});

test('only trusted clicks on the macOS links signal installation intent', () => {
  const { events, controls } = fixture('/');
  const link = controls.get('.mac-install a');
  assert.equal(link.type, 'click');
  link.handler({ isTrusted: false });
  link.handler({ isTrusted: true, target: { href: 'https://example.org/GitFS.pkg' } });
  assert.deepEqual(events, [['home_install']]);
});

test('each setup action emits only its fixed name, including edited downloads', () => {
  for (const [path, names] of [
    ['/', ['open_memory_guide', 'home_install', 'home_install', 'demo_history']],
    ['/docs/agent-memory/', ['guide_install', 'guide_template']],
    ['/templates/memory-md/', ['template_download']],
    ['/blog/', []],
  ]) {
    const { events, controls } = fixture(path);
    for (const { type, handler } of controls.values()) {
      if (type === 'click') handler({ isTrusted: true, target: { href: 'blob:private' } });
    }
    assert.deepEqual(events, names.map(name => [name]));
  }
});
