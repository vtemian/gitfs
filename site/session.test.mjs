import assert from 'node:assert/strict';
import test from 'node:test';
import { playSession } from './static/session.mjs';

function replay(t, count, reducedMotion = false) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const events = [];
  const stop = playSession({
    count, reducedMotion,
    onRead: index => events.push(index),
    onFinish: () => events.push('done'),
  });
  return { events, stop, tick: ms => t.mock.timers.tick(ms) };
}

for (const reducedMotion of [false, true]) {
  test('files appear one by one before the session finishes, reduced motion = ' + reducedMotion, t => {
    const { events, tick } = replay(t, 3, reducedMotion);
    const delay = reducedMotion ? 400 : 800;
    assert.deepEqual(events, [0]);
    tick(delay);
    assert.deepEqual(events, [0, 1]);
    tick(delay);
    assert.deepEqual(events, [0, 1, 2]);
    tick(delay);
    assert.deepEqual(events, [0, 1, 2, 'done']);
  });
}

test('leaving a session prevents later reads and completion', t => {
  const { events, tick, stop } = replay(t, 3);
  tick(800);
  stop();
  tick(5000);
  assert.deepEqual(events, [0, 1]);
});

test('an empty session finishes immediately', t => {
  assert.deepEqual(replay(t, 0).events, ['done']);
});
