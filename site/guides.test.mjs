import assert from 'node:assert/strict';
import test from 'node:test';
import { connectPreviews } from './static/guides.mjs';

function directory() {
  const map = { dataset: {} };
  const rows = ['agent-memory', 'memory-md', 'codex-memory'].map(guide => {
    const link = new EventTarget();
    const button = Object.assign(new EventTarget(), { ariaExpanded: 'false' });
    return {
      link, button, dataset: { guide },
      classList: { active: false, add() { this.active = true; }, remove() { this.active = false; } },
      querySelector: key => ({ '.guide-link': link, button })[key],
    };
  });
  rows[0].classList.add('active');
  connectPreviews({
    classList: new Set(),
    querySelector: key => ({ '.guide-map': map, '.active': rows[0] })[key],
    querySelectorAll: () => rows,
  });
  return { rows, map, selected: () => rows.filter(r => r.classList.active).map(r => r.dataset.guide) };
}

test('hover and keyboard focus switch the same preview, which stays open on pointer exit', () => {
  const { rows, selected, map } = directory();
  assert.deepEqual(selected(), ['agent-memory']);
  rows[2].link.dispatchEvent(Object.assign(new Event('pointerenter'), { pointerType: 'mouse' }));
  rows[2].link.dispatchEvent(new Event('pointerleave'));
  assert.deepEqual(selected(), ['codex-memory']);
  assert.equal(map.dataset.guide, 'codex-memory');
  rows[1].link.dispatchEvent(new Event('focus'));
  assert.deepEqual(selected(), ['memory-md']);
  assert.equal(map.dataset.guide, 'memory-md');
});

test('touch leaves links alone and each preview button expands independently', () => {
  const { rows, selected } = directory();
  const { link, button } = rows[1];
  link.dispatchEvent(Object.assign(new Event('pointerenter'), { pointerType: 'touch' }));
  assert.deepEqual(selected(), ['agent-memory']);
  assert.equal(link.dispatchEvent(new Event('click', { cancelable: true })), true);
  assert.equal(button.ariaExpanded, 'false');
  button.dispatchEvent(new Event('click'));
  assert.equal(button.ariaExpanded, 'true');
  assert.equal(rows[0].button.ariaExpanded, 'false');
  button.dispatchEvent(new Event('click'));
  assert.equal(button.ariaExpanded, 'false');
});
