import assert from 'node:assert/strict';
import test from 'node:test';
import { autoMount, previewMount } from './static/mount.mjs';

function setup(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const view = new EventTarget();
  view.requestAnimationFrame = callback => setTimeout(callback, 16);
  const calls = [];
  const cancel = autoMount(view, (...args) => calls.push(args));
  view.dispatchEvent(new Event('pageshow'));
  const scroll = () => view.dispatchEvent(new Event('scroll'));
  const wheel = (deltaY, deltaX = 0, ctrlKey = false) =>
    view.dispatchEvent(Object.assign(new Event('wheel'), { deltaY, deltaX, ctrlKey }));
  return { calls, cancel, scroll, wheel };
}

for (const trigger of ['scroll', 'wheel', 'timeout']) {
  test(`auto-mount runs once when ${trigger} happens first`, t => {
    const { calls, scroll, wheel } = setup(t);
    t.mock.timers.tick(16);
    scroll(); // Restoring the previous scroll position.
    wheel(0, 40);
    wheel(10, 0, true);
    t.mock.timers.tick(2999 - 16);
    assert.deepEqual(calls, []);

    if (trigger === 'scroll') scroll();
    if (trigger === 'wheel') wheel(-10);
    if (trigger === 'timeout') t.mock.timers.tick(1);
    assert.deepEqual(calls, [[]]);

    scroll();
    wheel(10);
    t.mock.timers.tick(3000);
    assert.deepEqual(calls, [[]]);
  });
}

test('manual interaction cancels both event triggers and the timer', t => {
  const { calls, cancel, scroll, wheel } = setup(t);
  t.mock.timers.tick(2999);
  cancel();
  scroll();
  wheel(10);
  t.mock.timers.tick(3000);
  assert.deepEqual(calls, []);
});

for (const reducedMotion of [false, true]) {
  test(`mount preview lists folders and runs Vim with ${reducedMotion ? 'reduced' : 'normal'} motion`, t => {
    const timers = t.mock.timers;
    timers.enable({ apis: ['setTimeout'] });
    const calls = [];
    previewMount({
      reducedMotion,
      typeCommand: () => calls.push('command'),
      showFolders: () => calls.push('folders'),
      typeVim: () => calls.push('vim'),
      openEditor: () => calls.push('editor'),
    });
    if (!reducedMotion) {
      timers.tick(699);
      assert.deepEqual(calls, []);
      timers.tick(1);
      assert.deepEqual(calls, ['command']);
      timers.tick(549);
      assert.deepEqual(calls, ['command']);
      timers.tick(1);
    }
    assert.deepEqual(calls, ['command', 'folders']);
    timers.tick(449);
    assert.deepEqual(calls, ['command', 'folders']);
    timers.tick(1);
    assert.deepEqual(calls, ['command', 'folders', 'vim']);
    timers.tick(reducedMotion ? 799 : 1449);
    assert.deepEqual(calls, ['command', 'folders', 'vim']);
    timers.tick(1);
    assert.deepEqual(calls, ['command', 'folders', 'vim', 'editor']);
    timers.tick(3000);
    assert.equal(calls.length, 4);
  });
}
