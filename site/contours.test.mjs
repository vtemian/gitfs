import assert from 'node:assert/strict';
import test from 'node:test';
import { bendPoint } from './static/contours.mjs';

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
