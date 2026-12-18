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

// Pace small handoffs for readability and keep larger trees quick to replay.
export function playSession({ count, reducedMotion, onRead, onFinish, onCheck }) {
  const delay = Math.min(reducedMotion ? 400 : 800, 4000 / count);
  let timer;
  function read(index) {
    if (index === count) {
      onFinish();
      if (onCheck) timer = setTimeout(onCheck, reducedMotion ? 350 : 650);
      return;
    }
    onRead(index);
    timer = setTimeout(() => read(index + 1), delay);
  }
  read(0);
  return () => clearTimeout(timer);
}
