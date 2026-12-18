// Sample each curve once. Its translated copies need independent points.
function sampleLines(svg, shapes) {
  const samples = new Map();
  return shapes.map(shape => {
    const path = shape.href ? svg.querySelector(shape.href.baseVal) : shape;
    if (!samples.has(path)) {
      const length = path.getTotalLength();
      const steps = Math.ceil(length / 3);
      samples.set(path, Array.from({ length: steps + 1 }, (_, i) => path.getPointAtLength(length * i / steps)));
    }
    const matrix = shape.transform.baseVal.consolidate()?.matrix;
    const line = document.createElementNS(svg.namespaceURI, 'polyline');
    const points = samples.get(path).map(sample => {
      const { x, y } = matrix ? sample.matrixTransform(matrix) : sample;
      const point = svg.createSVGPoint();
      point.x = x;
      point.y = y;
      return { x: point.x, y: point.y, current: line.points.appendItem(point) };
    });
    return { line, points };
  });
}

// Work in CSS pixels so the same small lift applies even on a tall, narrow map.
export function bendPoint({ x, y, current }, cursor, ease) {
  let tx = x, ty = y;
  if (cursor) {
    const dx = (x - cursor.x) * cursor.sx;
    const dy = (y - cursor.y) * cursor.sy;
    const falloff = Math.max(0, 1 - (dx * dx + dy * dy) / (88 * 88)) ** 2;
    tx += dx * .16 * falloff / cursor.sx;
    ty += (dy * .16 - 3) * falloff / cursor.sy;
  }
  const dx = tx - current.x, dy = ty - current.y;
  if (!dx && !dy) return false;
  const moving = Math.abs(dx) + Math.abs(dy) > .04;
  current.x = moving ? current.x + dx * ease : tx;
  current.y = moving ? current.y + dy * ease : ty;
  return moving;
}

export function trackContours(svg, reduced, aim) {
  const desktop = svg.parentElement;
  const doc = svg.ownerDocument;
  const view = doc.defaultView;
  const passive = { passive: true, capture: true };
  let finger, pending;

  function pointAt({ clientX, clientY }, target) {
    if (!desktop.contains(target) || target.closest('.window, .mount-icons')) return aim(null);
    const { left, top, width, height } = svg.getBoundingClientRect();
    const sx = width / svg.viewBox.baseVal.width, sy = height / svg.viewBox.baseVal.height;
    aim({ x: (clientX - left) / sx, y: (clientY - top) / sy, sx, sy });
  }

  function release() {
    if (pending != null) view.cancelAnimationFrame(pending);
    pending = finger = null;
    aim(null);
  }

  // Native panning cancels pointer events. Touch events continue, but their
  // target stays at the start of the gesture, so hit-test once per frame.
  function follow() {
    if (!finger) return aim(null);
    pending ??= view.requestAnimationFrame(() => {
      pending = null;
      pointAt(finger, doc.elementFromPoint(finger.clientX, finger.clientY));
    });
  }

  function touch(event) {
    if (reduced.matches || event.touches.length !== 1) return release();
    const next = event.touches[0];
    if (event.type === 'touchmove' && finger?.identifier !== next.identifier) return;
    finger = next;
    follow();
  }

  view.addEventListener('touchstart', touch, passive);
  view.addEventListener('touchmove', touch, passive);
  view.addEventListener('touchend', release, passive);
  view.addEventListener('touchcancel', release, passive);
  view.addEventListener('scroll', follow, { passive: true });
  view.addEventListener('resize', follow);
  view.addEventListener('blur', release);
  reduced.addEventListener('change', release);

  desktop.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse' || finger) return;
    if (reduced.matches || event.buttons) return aim(null);
    pointAt(event, event.target);
  });
  const leave = event => {
    if (event.pointerType === 'mouse' && !finger) aim(null);
  };
  desktop.addEventListener('pointerleave', leave);
  desktop.addEventListener('pointercancel', leave);
}

export function animateContours(svg) {
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const shapes = [...svg.children];
  let lines, cursor, frame, last;

  function draw(time) {
    const ease = 1 - Math.exp(-Math.max(1, time - last) / 65);
    last = time;
    let moving = false;
    for (const { points } of lines) {
      for (const point of points) {
        if (bendPoint(point, cursor, ease)) moving = true;
      }
    }
    frame = moving ? requestAnimationFrame(draw) : null;
    if (!moving && !cursor) svg.replaceChildren(...shapes);
  }

  function aim(next) {
    if (!cursor && !next) return;
    if (!cursor && !frame) {
      lines ??= sampleLines(svg, shapes);
      svg.replaceChildren(...lines.map(({ line }) => line));
    }
    cursor = next;
    if (!frame) {
      last = performance.now() - 16;
      frame = requestAnimationFrame(draw);
    }
  }

  trackContours(svg, reduced, aim);
  reduced.addEventListener('change', () => {
    if (reduced.matches && lines) {
      cancelAnimationFrame(frame);
      svg.replaceChildren(...shapes);
      lines = cursor = frame = null;
    }
  });
}
