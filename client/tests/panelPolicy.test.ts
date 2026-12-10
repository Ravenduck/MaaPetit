import { describe, it, expect } from 'vitest';
import {
  applyPanelChanges,
  projectInstance,
  resolveChoices,
  taskChoice,
} from '../src/services/panelPolicy';
import type { Instance, ProjectInterface, SelectedTask } from '../src/types/interface';

const pi: ProjectInterface = {
  interface_version: 2,
  name: 'example',
  controller: [],
  resource: [],
  task: [{ name: 'daily', entry: 'daily', option: ['mode', 'count', 'localFile'] }],
  option: {
    mode: { cases: [{ name: 'normal' }, { name: 'short' }] },
    count: { type: 'input', inputs: [{ name: 'value', pipeline_type: 'int' }] },
    localFile: { type: 'input', inputs: [{ name: 'file', input_type: 'file' }] },
  },
};
const local: SelectedTask = {
  id: 'daily1',
  taskName: 'daily',
  enabled: true,
  expanded: false,
  optionValues: {
    localFile: { type: 'input', values: { file: 'desktop-only' } },
    mode: { type: 'select', caseName: 'normal' },
  },
};
const instance: Instance = {
  id: 'group1',
  name: 'Daily',
  selectedTasks: [local],
  isRunning: false,
  savedDevice: { connectedProgramPath: 'desktop-game' },
};
const before = () => projectInstance(pi, instance.id, instance.name, instance.selectedTasks);
describe('remote task authorization', () => {
  it('carries ordinary choices and retains desktop-only option values', () => {
    const choice = taskChoice(pi, local);
    expect(choice.options).not.toHaveProperty('localFile');
    choice.options.mode = { type: 'select', caseName: 'short' };
    const [resolved] = resolveChoices(pi, instance, [choice]);
    expect(resolved.optionValues).toEqual({ ...local.optionValues, mode: choice.options.mode });
    expect(local.optionValues.mode).toEqual({ type: 'select', caseName: 'normal' });
  });
  it('rejects unknown options, nonnumeric counts, identifier substitution and new special tasks', () => {
    const c = taskChoice(pi, local);
    for (const change of [
      { options: { localFile: local.optionValues.localFile } },
      { options: { count: { type: 'input', values: { value: 'invalid' } } } },
      { options: { mode: { type: 'select', caseName: 'unspecified' } } },
      { taskName: 'unknown' },
      { id: 'new', taskName: '__MXU_LAUNCH__' },
    ])
      expect(() => resolveChoices(pi, instance, [{ ...c, ...change } as typeof c])).toThrow();
    expect(() => resolveChoices(pi, instance, [c, c])).toThrow();
  });
  it('applies schedules and task changes while preserving trusted profile settings', () => {
    const after = before();
    after.tasks[0].enabled = false;
    after.schedules = [{ id: 'slot', name: 'Morning', weekdays: [1], times: ['08:30'], enabled: true }];
    const changes = [{ before: before(), after: { ...after, savedDevice: {}, preActions: [] } }];
    const [next] = applyPanelChanges(pi, [instance], changes, {});
    expect(next.savedDevice).toEqual(instance.savedDevice);
    expect(next.selectedTasks[0].optionValues.localFile).toEqual(local.optionValues.localFile);
    expect(next.schedulePolicies).toEqual(after.schedules);
    expect(() => applyPanelChanges(pi, [next], changes, {})).toThrow();
    after.schedules[0].times = ['25:00'];
    expect(() => applyPanelChanges(pi, [instance], changes, {})).toThrow();
  });
  it('creates a profile with local defaults and rejects closing a running profile', () => {
    const after = { ...before(), id: 'new' };
    const [created] = applyPanelChanges(pi, [], [{ before: null, after }], {});
    expect(created).not.toHaveProperty('savedDevice');
    expect(created.selectedTasks[0].optionValues.localFile).not.toEqual(local.optionValues.localFile);
    expect(() =>
      applyPanelChanges(pi, [{ ...instance, isRunning: true }], [{ before: before(), after: null }], {}),
    ).toThrow();
  });
});
