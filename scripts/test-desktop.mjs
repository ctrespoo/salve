// The same disposable account and Windows profile survive a client restart.
import { strict as assert } from 'node:assert';
import { withDesktop } from './desktop-driver.mjs';
import { eventually, register } from './test-matrix.mjs';

const me = await register('Lia Alves');
const peer = await register('Bia Santos');
const { room_id: room } = await peer.api('/createRoom', 'POST', {
  preset: 'trusted_private_chat', is_direct: true, invite: [me.id],
  initial_state: [{ type: 'm.room.history_visibility', state_key: '', content: { history_visibility: 'shared' } }],
});
const root = '/rooms/' + encodeURIComponent(room);
const send = async (body, txn) => (await peer.api(root + '/send/m.room.message/' + txn, 'PUT',
  { msgtype: 'm.text', body })).event_id;
const outgoing = async () => (await peer.api(root + '/messages?dir=b&limit=30')).chunk
  .filter(m => m.sender === me.id && m.type === 'm.room.message');
await send('Ready for tonight?', 1);

await withDesktop('localhost:18008', async launch => {
  await launch(async ({ drive, click, key, type, capture }) => {
    await capture('login');
    await type(me.username);
    await key('enter');
    await type(me.password);
    await key('enter');
    await eventually('desktop login', async () => (await me.api('/devices')).devices.length === 2);
    await drive('wait 3300');
    await capture('invite');
    await click(202,271);
    await capture('review');
    await click(891,549);
    await eventually('membership', async () => (await peer.api(root + '/joined_members')).joined[me.id], 6000);
    await drive('wait 1200');
    let since = (await peer.api('/sync?timeout=0')).next_batch;
    const incoming = await send('Want to play?', 2);
    await eventually('a public read receipt without typing or clicking', async () => {
      const update = await peer.api('/sync?timeout=1200&since=' + encodeURIComponent(since));
      since = update.next_batch;
      return update.rooms?.join?.[room]?.ephemeral?.events?.some(e =>
        e.type === 'm.receipt' && e.content[incoming]?.['m.read']?.[me.id]);
    }, 10000);
    console.log('Peer saw the Windows read receipt without typing or clicking.');
    await capture('incoming');
    await click(755,777);
    await type('Yes, at eight!');
    await key('enter');
    await eventually('outgoing message',async () => (await outgoing()).some(m => m.content.body === 'Yes, at eight!'));
    await type('See you soon');
    await drive('wait 1350');
    await capture('draft');
    console.log('Windows sign-in, invitation, direct chat and outgoing text passed.');
  });
  await launch(async ({ drive, click, key, type, capture }) => {
    await capture('restore');
    await click(178,274);
    await drive('wait 2000');
    await capture('restored-draft');
    await click(755,777);
    await key('enter');
    await eventually('draft after restart', async () => (await outgoing()).some(m => m.content.body === 'See you soon'));
    assert.equal((await outgoing()).length,2);
    assert.equal((await me.api('/devices')).devices.length,2);
    console.log('Windows session and draft restored without duplicate sends or devices.');
    if (process.argv.includes('--profile')) {
      await click(40, 790);
      await drive('wait 1100');
      await capture('my-profile');
      await click(552, 611);
      await capture('choose-mode');
      await click(571, 288);
      await click(526, 432);
      await type('Concentrating');
      await capture('choose-busy');
      await key('enter');
      const observed = () => peer.api('/presence/' + encodeURIComponent(me.id) + '/status');
      await eventually('Busy is standard Matrix online', async () => {
        const state = await observed();
        return state.presence === 'online' && state.status_msg === 'Concentrating';
      });
      await drive('wait 1200');
      await capture('busy-saved');

      await drive('scroll 1120 700 0 -640');
      await drive('wait 550');
      await capture('edit-style');
      // Save a style with an empty bio, then stage removal before confirming it.
      await click(685, 337);
      await click(618, 626);
      await click(1182, 686);
      await click(688, 781);
      await drive('scroll 1120 709 0 -2800');
      await drive('wait 650');
      await capture('style-preview');
      const field = 'io.github.ctrespoo.salve.profile';
      const profile = async () => (await peer.api('/profile/' + encodeURIComponent(me.id)))[field];
      assert.equal(await profile(), undefined);
      await click(1171, 776);
      const saved = await eventually('publish public style', profile);
      assert.deepEqual(saved, { v: 2, cover: 'laje', palette: 'plum', gradient: true,
        decoration: 'spark', fields: [], bio: '' });
      await drive('wait 850');
      await drive('scroll 1120 709 0 -2500');
      await drive('wait 500');
      await capture('published');
      await click(578, 774);
      await drive('scroll 1120 709 0 -2500');
      await drive('wait 500');
      await capture('style-defaults');
      assert.deepEqual(await profile(), saved);
      await click(1170, 773);
      await drive('wait 1000');
      await capture('cleared');
      await eventually('remove style explicitly', async () => (await profile()) === undefined);
      console.log('Windows Busy mapping, public style, preview and removal passed.');
    }
  });
});
