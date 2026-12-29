// Exercise Windows-only window chrome and the actual GPUI panel controls.
// Use only with the local lab and the driver build, never a personal profile.
import { strict as assert } from 'node:assert';
import { withDesktop } from './desktop-driver.mjs';
import { eventually, recognitionFixture, register } from './test-matrix.mjs';

const me = await register('Lia Alves');
const peer = await register('Bia Santos');
const { channel, space, prefix } = await recognitionFixture(me, peer);
const { room_id: dm } = await me.api('/createRoom', 'POST', {
  preset: 'trusted_private_chat', is_direct: true, invite: [peer.id],
});
const direct = '/rooms/' + encodeURIComponent(dm);
await peer.api(direct + '/join', 'POST', {});
// Another client left a misleading m.direct entry for this two-member
// channel. Its membership in the Space must take precedence.
await me.api('/user/' + encodeURIComponent(me.id) + '/account_data/m.direct', 'PUT', { [peer.id]: [dm, channel] });
const state = '/rooms/' + encodeURIComponent(space) + '/state/';
const readTag = async () => (await me.api(state + prefix + 'identity/')).tag;
const powers = await me.api(state + 'm.room.power_levels/');
const myBadges = async () => {
  const events = await me.api(state.slice(0, -1));
  return events.find(e => e.type === prefix + 'badges' && e.state_key === 'member:' + me.id)?.content;
};
const field = 'io.github.ctrespoo.salve.profile';
await me.api('/profile/' + encodeURIComponent(me.id) + '/' + field, 'PUT', {
  [field]: { v: 2, cover: 'laje', palette: 'plum', gradient: true, decoration: 'spark', fields: [], bio: 'Hello!' },
});
await me.api('/rooms/' + encodeURIComponent(channel) + '/send/m.room.message/2', 'PUT', {
  msgtype: 'm.text', body: 'See you there!',
});

await withDesktop('localhost:18008', launch => launch(async ({ drive, click, key, type, capture }) => {
  await type(me.username);
  await key('enter');
  await type(me.password);
  await key('enter');
  await eventually('Windows login', async () => (await me.api('/devices')).devices.length === 2);
  await drive('wait 4000');
  await click(40, 155);
  await drive('wait 1000');
  await capture('community');
  // A duplicate hover style used to abort GPUI during the first selected frame.
  for (const [panel, x] of [['members', 1140], ['search', 1188], ['pinned', 1092], ['threads', 1044]]) {
    await click(x, 73);
    if (panel === 'search') {
      await type('See you');
      await key('enter');
      await drive('wait 600');
    }
    await capture('community-' + panel);
    if (panel === 'threads') await key('escape');
    else await click(1236, 73);
  }
  await click(1127, 17);
  await type('See you');
  await key('enter');
  await drive('wait 1000');
  await capture('community-global-search');
  await key('escape');
  await click(465, 665);
  await drive('wait 850');
  await capture('community-self');
  await click(551, 490);
  await key('ctrl-a');
  await type('MAR');
  await key('enter');
  await capture('community-review');
  assert.equal(await readTag(), 'LUA', 'Preparing a tag must not publish it');
  await click(707, 418);
  await eventually('confirmed tag change', async () => await readTag() === 'MAR', 5000);
  await drive('wait 1000');
  await capture('community-published');
  // Review a batch in each direction. A preview must not change Space state.
  for (const [action, y] of [['grant', 490], ['revoke', 529]]) {
    const before = await myBadges();
    await click(720, y);
    await click(558, 465);
    await click(770, 537);
    await capture('community-' + action);
    await click(650, 600);
    await capture('community-review-' + action);
    assert.deepEqual(await myBadges(), before, 'Review must not change badges');
    await click(718, 482);
    const after = await eventually('confirmed badge ' + action, async () => {
      const value = await myBadges();
      return value && (action === 'grant' ? value.badges?.length === 2 : !value.badges) && value;
    }, 6000);
    if (action === 'grant') assert.deepEqual(after.badges, ['artist', 'organizer']);
    else assert.deepEqual(after, {});
    await drive('wait 1000');
    await capture('community-after-' + action);
  }
  const { testBadges } = await import('./test-badges.mjs');
  await testBadges({ click, key, type, capture, delay: ms => drive('wait ' + ms) }, me, { space, prefix });
  assert.deepEqual(await me.api(state + 'm.room.power_levels/'), powers, 'Badges must not change permissions');
  await key('escape');
  let since = (await me.api('/sync?timeout=0')).next_batch;
  const incoming = await peer.api('/rooms/' + encodeURIComponent(channel) + '/send/m.room.message/3',
    'PUT', { msgtype: 'm.text', body: 'Channel message' });
  await eventually('private channel receipt', async () => {
    const sync = await me.api('/sync?since=' + encodeURIComponent(since) + '&timeout=750');
    since = sync.next_batch;
    for (const event of sync.rooms?.join?.[channel]?.ephemeral?.events ?? []) {
      if (event.type !== 'm.receipt') continue;
      const markers = event.content[incoming.event_id];
      assert(!markers?.['m.read']?.[me.id], 'A channel must not publish a read receipt');
      if (markers?.['m.read.private']?.[me.id]) return true;
    }
  }, 10000);
  await peer.api(direct + '/send/m.room.message/dm', 'PUT', { msgtype: 'm.text', body: 'Anyone home?' });
  await drive('wait 1300');
  await capture('community-unread');
  await click(40, 67);
  await capture('community-chats');
  await click(180, 269);
  await drive('wait 900');
  await click(753, 777);
  await type('Back in chats');
  await key('enter');
  await eventually('bird opens direct chats', async () =>
    (await peer.api(direct + '/messages?dir=b&limit=10')).chunk.some(event =>
      event.sender === me.id && event.content.body === 'Back in chats'), 5500);
}));
console.log('Windows panels, tag confirmation, badge grant and revocation, private channel reads and chats shortcut passed.');
