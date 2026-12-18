// Pace small handoffs for readability and keep larger trees quick to replay.
export function playSession({ count, reducedMotion, onRead, onFinish }) {
  const delay = Math.min(reducedMotion ? 400 : 800, 4000 / count);
  let timer;
  function read(index) {
    if (index === count) return onFinish();
    onRead(index);
    timer = setTimeout(() => read(index + 1), delay);
  }
  read(0);
  return () => clearTimeout(timer);
}
