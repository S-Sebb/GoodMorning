// OpenCode 2.1.4 exposes a Code Mode `execute` tool whenever any built-in
// codemode tool is registered, which traps models into calling `tools.shell`
// inside the sandbox instead of the real `shell` tool. Deny `execute` on
// GoodMorning's primary agents so neither the tool nor its catalog is sent.
export const NO_EXECUTE_AGENTS = ['build', 'secretary'];

export function disableExecute(editor) {
  for (const id of NO_EXECUTE_AGENTS) {
    if (!editor.get(id)) continue;
    editor.update(id, agent => {
      const permissions = Array.isArray(agent.permissions) ? agent.permissions : [];
      if (permissions.some(rule => rule?.action === 'execute' && rule?.resource === '*' && rule?.effect === 'deny')) {
        agent.permissions = permissions;
        return;
      }
      agent.permissions = [...permissions, {action: 'execute', resource: '*', effect: 'deny'}];
    });
  }
}

export default {
  id: 'goodmorning-no-execute',
  async setup(context) {
    await context.agent.transform(disableExecute);
  },
};
