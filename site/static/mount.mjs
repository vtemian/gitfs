// A wheel gesture also works when the whole page fits in the viewport.
export function autoMount(view, start) {
  const controller = new AbortController();
  const options = { passive: true, signal: controller.signal };
  const timer = setTimeout(launch, 3000);
  function cancel() {
    clearTimeout(timer);
    controller.abort();
  }
  function launch() {
    cancel();
    start();
  }
  // Give the browser a full paint to restore scroll position after a refresh.
  view.addEventListener('pageshow', () => {
    view.requestAnimationFrame(() => {
      view.requestAnimationFrame(() => view.addEventListener('scroll', launch, options));
    });
  }, { ...options, once: true });
  view.addEventListener('wheel', event => {
    if (event.deltaY && !event.ctrlKey) launch();
  }, options);
  return cancel;
}

// Keep the directory listing readable even when animations are disabled.
export function previewMount({ reducedMotion, typeCommand, showFolders, typeVim, openEditor }) {
  function edit() {
    typeVim();
    setTimeout(openEditor, reducedMotion ? 800 : 1450);
  }
  function showResult() {
    showFolders();
    setTimeout(edit, 450);
  }
  function list() {
    typeCommand();
    if (reducedMotion) showResult();
    else setTimeout(showResult, 550);
  }
  if (reducedMotion) list();
  else setTimeout(list, 700);
}
