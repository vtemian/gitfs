import { animateContours } from './contours.mjs';

export function connectPreviews(list) {
  const map = list.querySelector('.guide-map');
  let active = list.querySelector('.active');

  for (const row of list.querySelectorAll('.guide-row')) {
    const link = row.querySelector('.guide-link');
    const toggle = row.querySelector('button');
    function select() {
      if (row === active) return;
      active.classList.remove('active');
      row.classList.add('active');
      map.dataset.guide = row.dataset.guide;
      active = row;
    }

    link.addEventListener('pointerenter', event => {
      if (event.pointerType !== 'touch') select();
    });
    link.addEventListener('focus', select);
    toggle.addEventListener('click', () => {
      toggle.ariaExpanded = String(toggle.ariaExpanded !== 'true');
      select();
    });
  }
  list.classList.add('interactive');
}

if (typeof document !== 'undefined') {
  const list = document.querySelector('.directory nav');
  connectPreviews(list);
  animateContours(list.querySelector('.contours'));
}
