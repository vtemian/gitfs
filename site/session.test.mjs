import assert from 'node:assert/strict';
import test from 'node:test';
import { nextTask, playSession } from './static/session.mjs';
import { autosave, notebook } from './static/notebook.mjs';

function replay(t, count, reducedMotion = false) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const events = [];
  const stop = playSession({
    files: Array.from({ length: count }, (_, i) => [i + '.md', '']), reducedMotion,
    onRead: index => events.push(index),
    onFinish: () => events.push('done'),
  });
  return { events, stop, tick: ms => t.mock.timers.tick(ms) };
}

for (const reducedMotion of [false, true]) {
  test('files appear one by one before the session finishes, reduced motion = ' + reducedMotion, t => {
    const { events, tick } = replay(t, 3, reducedMotion);
    const delay = reducedMotion ? 750 : 1500;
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
  tick(1500);
  stop();
  tick(5000);
  assert.deepEqual(events, [0, 1]);
});

test('an empty session finishes immediately', t => {
  assert.deepEqual(replay(t, 0).events, ['done']);
});

test('only the first open list item outside code changes, preserving the rest byte for byte', () => {
  const before = [
    '# Sarcini 🐞', '- [X] Done', 'Example [ ]', '    - [ ] Indented code',
    '````md', '```', '- [ ] Example', '````', '~~~', '* [ ] Another example', '~~~',
    '- [ ]  ', '  * [ ]  Try [ ] again  ', '1. [ ] Follow up', '',
  ].join('\r\n');
  const task = nextTask([['prefs.md', '- [ ] Ignore'], ['next.md', before]]);
  assert.equal(before.slice(task.start, task.end), '  * [ ]  Try [ ] again  ');
  assert.equal(task.checked, '  * [x]  Try [ ] again  ');
  assert.equal(task.text, before.replace('* [ ]  Try', '* [x]  Try'));
  assert.equal(nextTask([['next.md', task.text]]).checked, '1. [x] Follow up');
});

test('missing, moved, empty and completed handoff notes have nothing to save', () => {
  for (const text of ['', 'Just a note', '- [x] Done\n- [X] Also done', '```\n- [ ] Example']) {
    assert.equal(nextTask([['next.md', text]]), undefined);
  }
  assert.equal(nextTask([['project/next.md', '- [ ] Skip']]), undefined);
  assert.equal(nextTask([]), undefined);
});

test('the agent checks one task after all reads and autosaves a separate snapshot', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saved = [];
  const saver = autosave(book, head => saved.push(head));
  const original = '- [ ] First\n- [ ] Second';
  saver.edit('next.md', original);
  const { files, id } = saver.checkout('prefs.md');
  const events = [];
  const task = nextTask(files);
  playSession({
    files, reducedMotion: false,
    onRead: (index, position) => events.push([position, files[index][0]]),
    onFinish: () => events.push('highlight'),
    onCheck: () => saver.edit('next.md', task.text),
  });
  for (const file of files) t.mock.timers.tick(1500);
  assert.deepEqual(events, [[1, 'prefs.md'], [2, 'project/tests.md'], [3, 'next.md'], 'highlight']);
  assert.equal(saver.dirty, false);
  t.mock.timers.tick(1500);
  assert.equal(saver.dirty, true);
  assert.equal(book.log[0].id, id);
  t.mock.timers.tick(1000);
  assert.deepEqual(saved, [book.log[1], book.log[0]]);
  assert.equal(book.log[1].tree['next.md'], original);
  assert.deepEqual(book.log[0].tree, { ...book.log[1].tree, 'next.md': '- [x] First\n- [ ] Second' });
});

test('opening the editor during the highlight cancels the agent edit', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const stop = playSession({
    files: [['next.md', '- [ ] Test']], reducedMotion: true,
    onRead() {}, onFinish() {}, onCheck: () => assert.fail('Late edit'),
  });
  t.mock.timers.tick(750);
  stop();
  t.mock.timers.tick(5000);
});
