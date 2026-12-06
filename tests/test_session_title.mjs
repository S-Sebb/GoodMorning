import assert from 'node:assert/strict';
import test from 'node:test';
import plugin, {sanitizeTitleMessages, stripTitleEnvelope} from '../integrations/opencode/session-title/index.js';

const HEADER = [
  '/secretary',
  'Browser chat: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
  'Runtime: /srv/goodmorning/accounts/alice',
  'Native session ID: ses_123',
  'Use this ID for --session and calendar --actor; browser chat/message IDs are not session IDs.',
  'Website language: en',
  'Secretary tone at request start: {"value":"warm and concise","source":"saved"}',
].join('\n');

test('strips leading envelope metadata and trailing Prepared context JSON', () => {
  const raw = `${HEADER}\n\nRemind me to buy oat milk\n\nPrepared context: {"ready":true,"memory":{"note":{"life":"Private secret"}}}`;
  assert.equal(stripTitleEnvelope(raw), 'Remind me to buy oat milk');
});

test('strips trailing Setup step JSON and Browser message marker', () => {
  const raw = `${HEADER.replace('/secretary', '/initialize')}\n\nCall yourself Pip\n\nSetup step: {"step":"secretary_name","contract":"..."}\n\nBrowser message: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb`;
  assert.equal(stripTitleEnvelope(raw), 'Call yourself Pip');
});

test('leaves plain user messages and assistant messages untouched', () => {
  const user = {role: 'user', content: [{type: 'text', text: 'What is on my list?'}]};
  const assistant = {
    role: 'assistant',
    content: [{type: 'text', text: 'Your list\n\nPrepared context: {"kept":true}'}],
  };
  const out = sanitizeTitleMessages([user, assistant]);
  assert.equal(out[0], user);
  assert.equal(out[1], assistant);
});

test('sanitizes array and string user content without mutating originals', () => {
  const msg1 = {
    role: 'user',
    content: [
      {type: 'text', text: `${HEADER}\n\nWeekend hiking plan\n\nPrepared context: {"active_tasks":{"items":[{"title":"Secret"}]}}`},
      {type: 'file', url: 'file:///tmp/photo.png'},
    ],
  };
  const msg2 = {
    role: 'user',
    content: `${HEADER}\n\n买燕麦奶\n\nPrepared context: {"memory":{"note":{"life":"隐私"}}}`,
  };
  const before1 = structuredClone(msg1);
  const before2 = structuredClone(msg2);
  const out = sanitizeTitleMessages([msg1, msg2]);
  assert.deepEqual(out[0].content, [
    {type: 'text', text: 'Weekend hiking plan'},
    {type: 'file', url: 'file:///tmp/photo.png'},
  ]);
  assert.equal(out[1].content, '买燕麦奶');
  assert.deepEqual(msg1, before1);
  assert.deepEqual(msg2, before2);
});

test('plugin registers title agent transform and title session hook', async () => {
  let titleSystem = null;
  let hookName = null;
  let hookCallback = null;
  let disposed = 0;

  const cleanup = await plugin.setup({
    agent: {
      transform: async fn => {
        const titleAgent = {system: ''};
        fn({
          get: name => (name === 'title' ? titleAgent : undefined),
          update: (name, updater) => {
            assert.equal(name, 'title');
            updater(titleAgent);
            titleSystem = titleAgent.system;
          },
        });
      },
    },
    session: {
      hook: async (name, cb) => {
        hookName = name;
        hookCallback = cb;
        return {dispose: async () => { disposed++; }};
      },
    },
  });

  assert.ok(titleSystem.includes('Prepared context:'));
  assert.equal(hookName, 'title');
  const event = {
    messages: [
      {role: 'user', content: [{type: 'text', text: `${HEADER}\n\nDentist appointment\n\nPrepared context: {"secret":"hide"}`}]},
    ],
  };
  await hookCallback(event);
  assert.equal(event.messages[0].content[0].text, 'Dentist appointment');
  assert.ok(!JSON.stringify(event.messages).includes('hide'));
  await cleanup();
  assert.equal(disposed, 1);
});
