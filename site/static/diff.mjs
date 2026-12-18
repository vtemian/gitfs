// Compare the saved snapshot to current/, keeping unchanged lines as context.
export function lineDiff(before, after) {
  const old = before === '' ? [] : before.split('\n');
  const now = after === '' ? [] : after.split('\n');
  const rows = [];
  let start = 0, endOld = old.length, endNow = now.length;
  while (start < endOld && start < endNow && old[start] === now[start]) {
    rows.push({ type: 'same', text: old[start++] });
  }
  while (endOld > start && endNow > start && old[endOld - 1] === now[endNow - 1]) {
    endOld--;
    endNow--;
  }

  // Find a longest common subsequence in the changed region. For very large
  // pastes show the region as one replacement instead of allocating a huge table.
  const width = endNow - start + 1;
  const cells = (endOld - start + 1) * width;
  const lengths = cells <= 1_000_000 ? new Uint32Array(cells) : null;
  const at = (i, j) => (i - start) * width + (j - start);
  if (lengths) {
    for (let i = endOld - 1; i >= start; i--) {
      for (let j = endNow - 1; j >= start; j--) {
        lengths[at(i, j)] = old[i] === now[j]
          ? 1 + lengths[at(i + 1, j + 1)]
          : Math.max(lengths[at(i + 1, j)], lengths[at(i, j + 1)]);
      }
    }
  }

  let i = start, j = start;
  while (i < endOld && j < endNow) {
    if (old[i] === now[j]) {
      rows.push({ type: 'same', text: old[i++] });
      j++;
    } else if (!lengths || lengths[at(i + 1, j)] >= lengths[at(i, j + 1)]) {
      rows.push({ type: 'remove', text: old[i++] });
    } else {
      rows.push({ type: 'add', text: now[j++] });
    }
  }
  while (i < endOld) rows.push({ type: 'remove', text: old[i++] });
  while (j < endNow) rows.push({ type: 'add', text: now[j++] });
  while (i < old.length) rows.push({ type: 'same', text: old[i++] });
  return rows;
}
