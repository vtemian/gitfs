const section = document.querySelector('.benchmarks');
const chart = section.querySelector('figure');
const rows = [...section.querySelectorAll('tbody tr')];
const pairs = [...chart.querySelectorAll('.pair')];
const plot = chart.querySelector('.plot');
const slider = plot.querySelector('input');
const [label, python, rust] = chart.querySelectorAll('.readout b');
const format = new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
let current, samples;

function inspect(run) {
  const { cells, dataset } = rows[current];
  const value = engine => format.format(samples[engine][run - 1]) + ' ' + dataset.unit;
  label.textContent = run ? 'Run ' + run : 'Median';
  python.textContent = run ? value('python') : cells[1].textContent;
  rust.textContent = run ? value('rust') : cells[2].textContent;
  pairs.forEach((pair, i) => pair.classList.toggle('inspected', i + 1 === run));
  if (run) {
    slider.value = run;
    slider.setAttribute('aria-valuetext', 'Run ' + run + ', Python ' + python.textContent + ', Rust ' + rust.textContent);
  }
}

function select(index) {
  current = (index + rows.length) % rows.length;
  const { cells, dataset } = rows[current];
  rows.forEach((row, i) => row.querySelector('button').setAttribute('aria-pressed', i === current));
  chart.querySelector('.workload').textContent = cells[0].textContent;
  chart.querySelector('strong').textContent = cells[3].textContent + (dataset.unit === 'ms' ? ' faster' : '');
  samples = { python: JSON.parse(dataset.python), rust: JSON.parse(dataset.rust) };
  const max = Math.max(...samples.python, ...samples.rust);
  const ceiling = Math.ceil(max / 100) * 100;
  plot.querySelector('.ceiling').textContent = ceiling + ' ' + dataset.unit;
  plot.querySelector('.midpoint').textContent = ceiling / 2;
  pairs.forEach((pair, i) => {
    pair.children[0].style.height = samples.python[i] / ceiling * 100 + '%';
    pair.children[1].style.height = samples.rust[i] / ceiling * 100 + '%';
  });
  slider.value = 1;
  slider.removeAttribute('aria-valuetext');
  inspect();
}

rows.forEach((row, i) => {
  const button = row.querySelector('button');
  button.disabled = false;
  row.onpointerenter = event => {
    if (event.pointerType === 'mouse' && i !== current) select(i);
  };
  button.onclick = () => {
    select(i);
    chart.scrollIntoView({ block: 'nearest' });
  };
});
chart.querySelectorAll('button').forEach((button, i) => {
  button.onclick = () => select(current + (i ? 1 : -1));
});
slider.oninput = slider.onfocus = () => inspect(slider.valueAsNumber);
slider.onpointermove = event => {
  const run = Math.floor(event.offsetX / slider.clientWidth * pairs.length) + 1;
  if (event.pointerType === 'mouse') inspect(Math.max(1, Math.min(pairs.length, run)));
};
slider.onpointerleave = event => { if (event.pointerType === 'mouse' && !slider.matches(':focus-visible')) inspect(); };
slider.onblur = () => inspect();
select(0);
chart.hidden = false;
