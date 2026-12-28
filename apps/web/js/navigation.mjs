// Keep a Pages project prefix while discarding query strings and fragments.
export function web_client_url(win = window) {
  return new URL('./', win.location.href).href;
}

// Never follow, persist or request the target here. Rust validates the Matrix
// address and asks the signed-in user to confirm, even on a restored session.
export function take_launch_link(win = window) {
  const { hash, pathname, search } = win.location;
  if (!hash.startsWith('#/')) return;
  win.history.replaceState(win.history.state, '', pathname + search);
  if (hash.length <= 8192) return 'https://matrix.to/' + hash;
}

// Same-URL history entries represent temporary phone screens. Never persist
// a room identifier, draft, call, or account reference in session history.
export function createBackStack(win) {
  const history = win.history;
  function depth(state) {
    const n = state?.salveBack;
    return Number.isInteger(n) && n > 0 && n <= 8 && n < history.length ? n : 0;
  }
  let current = depth(history.state);
  let desired = current;
  let pending = 0;
  let traversing = false;

  function sync() {
    if (traversing || pending || depth(history.state) !== current) return;
    if (desired < current) {
      // The user closed a screen from inside Salve. Consume its entry once
      // without closing a second screen when the asynchronous pop arrives.
      traversing = true;
      try {
        history.go(desired - current);
      } catch {
        traversing = false;
      }
      return;
    }
    while (current < desired) {
      try {
        history.pushState({ salveBack: current + 1 }, '');
      } catch {
        return; // Restricted history in an embedded browser.
      }
      current++;
    }
  }

  win.addEventListener('popstate', event => {
    const previous = current;
    current = depth(event.state);
    if (traversing) {
      traversing = false;
    } else if (current < previous) {
      pending = Math.min(desired, pending + previous - current);
    } else if (current > previous) {
      pending = Math.max(0, pending - (current - previous));
    }
    sync();
  });

  return {
    set(steps) {
      if (!Number.isInteger(steps) || steps < 0 || steps > 8) return;
      desired = steps;
      sync();
    },
    take() {
      if (!pending) return false;
      pending--;
      return true;
    },
  };
}

let stack;
export function set_back_steps(depth) {
  (stack ??= createBackStack(window)).set(depth);
}
export function take_back_request() {
  return stack?.take() ?? false;
}
