import { expect, it, vi } from 'vitest';
import type { ProjectInterface, Instance } from '../src/types/interface';
import { listenForPanelRequests } from '../src/services/panelControl';

const mocks = vi.hoisted(() => ({
  listen: vi.fn(), invoke: vi.fn(), start: vi.fn(), append: vi.fn(), update: vi.fn(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ listen: mocks.listen }) }));
vi.mock('../src/services/taskStartService', () => ({ taskStartService: { start: mocks.start } }));
vi.mock('../src/services/maaService', () => ({ maaService: { runTask: mocks.append, overridePipeline: mocks.update } }));
vi.mock('@/utils', () => ({ generateTaskPipelineOverride: () => 'desktop-generated' }));
vi.mock('@/stores/appStore', () => ({ useAppStore: { getState: () => state } }));

const pi: ProjectInterface = { interface_version: 2, name: 'test', controller: [], resource: [],
  task: [{ name: 'daily', entry: 'local-entry' }] };
const instance: Instance = { id: 'one', name: 'Desktop', isRunning: true,
  savedDevice: { connectedProgramPath: 'local-game' },
  selectedTasks: [{ id: 'row', taskName: 'daily', expanded: false, enabled: true, optionValues: {} }] };
const state = {
  configPersistenceReady: true, projectInterface: pi, instances: [instance], selectedController: {},
  selectedResource: {}, globalOptionValues: {}, findMaaTaskIdBySelectedTaskId: () => 67,
  instanceTaskRunStatus: { one: { row: 'pending' } },
};
it('dispatches authenticated task choices to local handlers and checks pending-job ownership', async () => {
  const stop = vi.fn().mockResolvedValue(true);
  mocks.invoke.mockResolvedValue(true);
  mocks.start.mockResolvedValue('started');
  await listenForPanelRequests(stop);
  const handler = mocks.listen.mock.calls[0][1];
  const send = (request: object) => handler({ payload: { id: 'ticket', request: { instance: 'one', ...request } } });
  const task = { id: 'row', taskName: 'daily', options: {} };
  await send({ action: 'start', tasks: [task] });
  expect(mocks.start).toHaveBeenCalledWith(expect.objectContaining({ savedDevice: instance.savedDevice }));
  await send({ action: 'append', task });
  expect(mocks.append).toHaveBeenCalledWith('one', 'local-entry', 'desktop-generated', 'row');
  await send({ action: 'update', task, job: 68 });
  expect(mocks.update).not.toHaveBeenCalled();
  await send({ action: 'update', task, job: 67 });
  expect(mocks.update).toHaveBeenCalledWith('one', 67, 'desktop-generated');
  await send({ action: 'stop' });
  expect(stop).toHaveBeenCalledWith('one');
  mocks.invoke.mockResolvedValueOnce(false);
  await send({ action: 'stop' });
  expect(stop).toHaveBeenCalledTimes(1);
});
