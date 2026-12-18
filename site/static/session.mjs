// Only change an unchecked Markdown list item in the root handoff note.
// Keep offsets into the original text so even CRLFs and trailing spaces survive.
export function nextTask(notes) {
  const text = notes.find(([path]) => path === 'next.md')?.[1];
  if (!text) return;
  let fence;
  for (const match of text.matchAll(/^.+$/gm)) {
    const line = match[0];
    const delimiter = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (fence) {
      if (delimiter?.[1].startsWith(fence) && !delimiter[2].trim()) fence = undefined;
      continue;
    }
    if (delimiter) {
      fence = delimiter[1];
      continue;
    }
    if (!/^ {0,3}(?:[-+*]|\d{1,9}[.)])[ \t]+\[ \][ \t]+\S/.test(line)) continue;
    const start = match.index;
    const end = start + line.length;
    const checked = line.replace('[ ]', '[x]');
    return { start, end, checked, text: text.slice(0, start) + checked + text.slice(end) };
  }
}

// Finish on the handoff note so the reader can watch the same line change.
export function playSession({ files, reducedMotion, onRead, onFinish, onCheck }) {
  const order = files.map((_, index) => index);
  const next = files.findIndex(([path]) => path === 'next.md');
  if (next >= 0) order.push(...order.splice(next, 1));
  const delay = Math.min(reducedMotion ? 750 : 1500, 7500 / Math.max(1, files.length));
  let timer;
  function read(step) {
    if (step === order.length) {
      onFinish();
      if (onCheck) timer = setTimeout(onCheck, reducedMotion ? 700 : 1500);
      return;
    }
    onRead(order[step], step + 1);
    timer = setTimeout(() => read(step + 1), delay);
  }
  read(0);
  return () => clearTimeout(timer);
}
