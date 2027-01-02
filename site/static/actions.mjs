// Browser-only signals. Never pass the original event, URLs or editor values.
export function observeActions(page, report) {
  function listen(selector, action, type = 'click') {
    for (const control of page.querySelectorAll(selector)) {
      function onAction(event) {
        if (!event.isTrusted) return;
        report(action);
        if (type === 'input') control.removeEventListener(type, onAction);
      }
      control.addEventListener(type, onAction);
    }
  }

  switch (page.location.pathname) {
    case '/':
      listen('.guides a[href="/docs/agent-memory/"]', 'open_memory_guide');
      listen('.actions a[href="/docs/usage/#installation"]', 'home_install');
      listen('.mac-install a', 'home_install');
      listen('#editor', 'demo_first_edit', 'input');
      listen('#history, .to-history', 'demo_history');
      break;
    case '/docs/agent-memory/':
      listen('article a[href="/docs/usage/#installation"]', 'guide_install');
      listen('article a[href="/templates/memory-md/"]', 'guide_template');
      break;
    case '/templates/memory-md/':
      listen('#note-save', 'template_download');
      break;
  }
}

if (typeof document !== 'undefined') {
  observeActions(document, detail => window.dispatchEvent(new CustomEvent('gitfs:action', { detail })));
}
