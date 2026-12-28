import { strict as assert } from 'node:assert';
import test from 'node:test';
import { createBackStack, take_launch_link, web_client_url } from './navigation.mjs';

test('opening a link keeps the Pages prefix, clears it once and preserves unrelated state', () => {
  const location = new URL('https://pages.test/salve/web/index.html?lang=pt#/!laje:test?via=test');
  const state = { source: 'landing' };
  const history = { state, replaceState(next, _, url) {
    assert.equal(next, state);
    location.href = new URL(url, location).href;
  } };
  const win = { history, location };
  assert.equal(web_client_url(win), 'https://pages.test/salve/web/');
  assert.equal(take_launch_link(win), 'https://matrix.to/#/!laje:test?via=test');
  assert.equal(location.href, 'https://pages.test/salve/web/index.html?lang=pt');
  assert.equal(take_launch_link(win), undefined);
  location.hash = '#other';
  assert.equal(take_launch_link(win), undefined);
  assert.equal(location.hash, '#other');
  location.hash = '#/' + 'x'.repeat(8193);
  assert.equal(take_launch_link(win), undefined);
  assert.equal(location.hash, '');
});

function fixture(initial = [null]) {
  const entries = [...initial];
  let index = entries.length - 1;
  let onPop, queued;
  const history = {
    get state() { return entries[index]; },
    get length() { return entries.length; },
    pushState(state, title, url) {
      assert.equal(url, undefined);
      entries.splice(++index, entries.length, state);
    },
    go(delta) {
      assert.equal(queued, undefined);
      assert(index + delta >= 0 && index + delta < entries.length);
      queued = delta;
    },
  };
  function pop(delta = queued) {
    assert(Number.isInteger(delta));
    queued = undefined;
    index += delta;
    onPop({ state: history.state });
  }
  const stack = createBackStack({
    history,
    addEventListener(name, listener) {
      assert.equal(name, 'popstate');
      onPop = listener;
    },
  });
  return { entries, history, pop, stack, queued: () => queued };
}

test('only depth is stored and a second system Back can arrive before a render', () => {
  const { entries, stack, pop, queued } = fixture();
  stack.set(0);
  assert.deepEqual(entries, [null]);
  stack.set(2);
  stack.set(2);
  assert.deepEqual(entries, [null, { salveBack: 1 }, { salveBack: 2 }]);
  pop(-1);
  pop(-1);
  assert(stack.take());
  stack.set(1);
  assert(stack.take());
  stack.set(0);
  assert(!stack.take());
  assert.equal(queued(), undefined);
});

test('an in-app button and another tap during traversal never close a third screen', () => {
  const { stack, history, pop, queued } = fixture();
  stack.set(2);
  stack.set(0);
  stack.set(1);
  assert.equal(queued(), -2);
  pop();
  assert(!stack.take());
  assert.deepEqual(history.state, { salveBack: 1 });
  assert.equal(history.length, 2);
});

test('a dirty form can stay open and a later Forward cannot reopen a chat', () => {
  const { stack, history, pop, queued } = fixture();
  stack.set(1);
  pop(-1);
  assert(stack.take());
  stack.set(1);
  assert.deepEqual(history.state, { salveBack: 1 });
  stack.set(0);
  pop();
  pop(1);
  assert.equal(queued(), -1);
  pop();
  assert(!stack.take());
  assert.equal(history.state, null);
});

test('a reload collapses existing phone entries, leaving unrelated history alone', () => {
  const { stack, pop, history } = fixture([{ source: 'launch' }, { salveBack: 1 }]);
  stack.set(0);
  pop();
  assert.deepEqual(history.state, { source: 'launch' });
  assert(!stack.take());
  for (const invalid of [-1, '1', 1, 1.5, 255]) {
    const f = fixture([{ salveBack: invalid }]);
    f.stack.set(0);
    assert.equal(f.queued(), undefined);
  }
});

test('unavailable history does not break normal in-app navigation', () => {
  const { stack, history } = fixture();
  history.pushState = () => { throw new Error('disabled'); };
  stack.set(1);
  stack.set(0);
  assert(!stack.take());
  assert.equal(history.length, 1);
});
