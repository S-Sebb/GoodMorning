import assert from 'node:assert/strict';
import test from 'node:test';
import plugin, {NO_EXECUTE_AGENTS, disableExecute} from '../integrations/opencode/no-execute/index.js';

function fakeEditor(initial) {
  const map = new Map(Object.entries(initial).map(([k, v]) => [k, structuredClone(v)]));
  return {
    get: id => map.get(id),
    update: (id, fn) => fn(map.get(id)),
    snapshot: () => Object.fromEntries(map.entries()),
  };
}

test('denies execute on build and secretary without touching other agents', () => {
  const editor = fakeEditor({
    build: {permissions: [{action: 'question', resource: '*', effect: 'allow'}]},
    secretary: {permissions: [{action: 'read', resource: 'src/*', effect: 'deny'}]},
    explore: {permissions: []},
  });
  disableExecute(editor);
  const after = editor.snapshot();
  for (const id of NO_EXECUTE_AGENTS) {
    assert.deepEqual(
      after[id].permissions.filter(rule => rule.action === 'execute'),
      [{action: 'execute', resource: '*', effect: 'deny'}],
    );
  }
  assert.deepEqual(after.explore.permissions, []);
});

test('is idempotent and tolerates missing agents or unset permissions', () => {
  const editor = fakeEditor({build: {}});
  disableExecute(editor);
  disableExecute(editor);
  assert.deepEqual(editor.snapshot().build.permissions, [
    {action: 'execute', resource: '*', effect: 'deny'},
  ]);
});

test('setup registers an agent.transform hook', async () => {
  const editor = fakeEditor({build: {permissions: []}});
  let called = 0;
  await plugin.setup({
    agent: {
      transform: async callback => {
        called++;
        callback(editor);
      },
    },
  });
  assert.equal(called, 1);
  assert.deepEqual(editor.snapshot().build.permissions, [
    {action: 'execute', resource: '*', effect: 'deny'},
  ]);
});
