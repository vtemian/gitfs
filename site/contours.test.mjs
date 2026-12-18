import assert from 'node:assert/strict';
import test from 'node:test';
import { bendPoint, trackContours } from './static/contours.mjs';

const point = (x, y) => ({ x, y, current: { x, y } });
const cursor = { x: 0, y: 0, sx: 1, sy: 1 };

test('the lift fades with distance and leaves points outside the circle still', () => {
  const center = point(0, 0), near = point(44, 0), far = point(64, 64);
  bendPoint(center, cursor, 1);
  bendPoint(near, cursor, 1);
  assert.deepEqual(center.current, { x: 0, y: -3 });
  assert.ok(near.current.x > near.x);
  assert.ok(center.current.y < near.current.y && near.current.y < 0);
  assert.equal(bendPoint(far, cursor, 1), false);
  assert.deepEqual(far.current, { x: 64, y: 64 });
});

test('unequal map scales preserve the same displacement in CSS pixels', () => {
  const a = point(24, -10), b = point(12, -20);
  bendPoint(a, cursor, 1);
  bendPoint(b, { ...cursor, sx: 2, sy: .5 }, 1);
  assert.equal(b.current.x * 2, a.current.x);
  assert.equal(b.current.y * .5, a.current.y);
});

test('a stationary cursor causes no drift and release eases back to exact rest', () => {
  const p = point(30, 10);
  bendPoint(p, cursor, 1);
  const bent = { ...p.current };
  assert.equal(bendPoint(p, cursor, .5), false);
  assert.deepEqual(p.current, bent);
  assert.equal(bendPoint(p, null, .5), true);
  assert.deepEqual(p.current, { x: (30 + bent.x) / 2, y: (10 + bent.y) / 2 });
  for (let i = 0; i < 20; i++) bendPoint(p, null, .5);
  assert.deepEqual(p.current, { x: 30, y: 10 });
  assert.equal(bendPoint(p, null, .5), false);
});

function tracking(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const view = new EventTarget(), reduced = new EventTarget();
  view.requestAnimationFrame = callback => setTimeout(callback, 16);
  view.cancelAnimationFrame = clearTimeout;
  const desktop = new EventTarget();
  const editor = { closest: selector => selector.includes('.window') };
  desktop.contains = target => target === desktop || target === editor;
  desktop.closest = () => null;
  const bounds = { left: 10, top: 20, width: 200, height: 100 };
  const svg = {
    parentElement: desktop,
    ownerDocument: { defaultView: view, elementFromPoint: x => x >= 100 ? editor : desktop },
    getBoundingClientRect: () => bounds,
    viewBox: { baseVal: { width: 100, height: 200 } },
  };
  const calls = [];
  trackContours(svg, reduced, cursor => calls.push(cursor));
  function touch(type, ...positions) {
    const touches = positions.map((clientX, identifier) => ({ identifier, clientX, clientY: 40 }));
    const event = Object.assign(new Event(type, { cancelable: true }), { touches });
    assert.equal(view.dispatchEvent(event), true, 'native gestures remain enabled');
  }
  const frame = () => t.mock.timers.tick(16);
  return { view, desktop, reduced, bounds, calls, touch, frame };
}

test('touch updates coalesce and native scrolling keeps tracking after pointer cancellation', t => {
  const { view, desktop, bounds, calls, touch, frame } = tracking(t);
  touch('touchstart', 30);
  touch('touchmove', 70);
  view.dispatchEvent(new Event('scroll'));
  assert.deepEqual(calls, []);
  frame();
  assert.deepEqual(calls, [{ x: 30, y: 40, sx: 2, sy: .5 }]);
  desktop.dispatchEvent(Object.assign(new Event('pointercancel'), { pointerType: 'touch' }));
  view.dispatchEvent(new Event('resize')); // The mobile address bar can collapse during a swipe.
  view.dispatchEvent(new Event('scroll'));
  bounds.top = 10;
  frame();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1], { x: 30, y: 60, sx: 2, sy: .5 });
});

test('a finger crossing the editor releases the bend and can return to the map', t => {
  const { calls, touch, frame } = tracking(t);
  touch('touchstart', 50);
  frame();
  touch('touchmove', 120);
  frame();
  touch('touchmove', 80);
  frame();
  assert.deepEqual(calls.map(cursor => cursor && cursor.x), [20, null, 35]);
  touch('touchend');
  assert.equal(calls.at(-1), null);
});

test('cancellation, pinching and reduced motion discard pending touch frames', t => {
  const { reduced, calls, touch, frame } = tracking(t);
  touch('touchstart', 30);
  touch('touchcancel');
  frame();
  touch('touchstart', 30);
  touch('touchstart', 30, 60);
  frame();
  touch('touchend', 30);
  touch('touchmove', 40);
  frame();
  touch('touchend');
  touch('touchstart', 30);
  reduced.matches = true;
  reduced.dispatchEvent(new Event('change'));
  frame();
  touch('touchstart', 30);
  frame();
  assert.ok(calls.length > 0 && calls.every(cursor => cursor === null));
});
