import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { useAppStore, flushSaveConfigAsync } from '@/stores/appStore';
import { isTaskCompatible, isBackgroundModeEnabled, isTaskBackgroundAllowed } from '@/stores/helpers';
import { getMxuSpecialTask } from '@/types/specialTasks';
import { resolveCompatTaskDef } from '@/types/pretasks';
import { generateTaskPipelineOverride } from '@/utils';
import { validateInstanceInputOptions } from '@/utils/inputOptionValidation';
import { validateInstanceCheckboxCounts } from '@/utils/checkboxOptionValidation';
import { applyPanelChanges, resolveChoices, type PanelChange, type TaskChoice } from './panelPolicy';
import { taskStartService } from './taskStartService';
import { maaService } from './maaService';

type Request =
  | { action: 'start'; instance: string; tasks: TaskChoice[] }
  | { action: 'stop'; instance: string }
  | { action: 'append'; instance: string; task: TaskChoice }
  | { action: 'update'; instance: string; task: TaskChoice; job: number }
  | { action: 'save'; changes: PanelChange[] };

let saving = false;
let starting = false;
async function execute(req: Request, stop: (id: string) => Promise<boolean>) {
  const state = useAppStore.getState();
  const pi = state.projectInterface;
  if (!pi || !state.configPersistenceReady) throw new Error('桌面端正在加载');
  if (req.action === 'save') {
    if (saving) throw new Error('桌面正在保存，请稍后重试');
    saving = true;
    try {
      const instances = applyPanelChanges(pi, state.instances, req.changes, state.selectedController);
      // Apply only after every change validates. Use the normal close path for tray/schedule cleanup.
      for (const old of state.instances) {
        if (!instances.some((i) => i.id === old.id)) state.removeInstance(old.id);
      }
      const activeInstanceId = useAppStore.getState().activeInstanceId ?? instances[0]?.id ?? null;
      useAppStore.setState({ instances, activeInstanceId });
      if (!(await flushSaveConfigAsync())) throw new Error('配置写入失败，请在桌面端确认');
      return true;
    } finally {
      saving = false;
    }
  }
  const instance = state.instances.find((i) => i.id === req.instance);
  if (!instance) throw new Error('未找到桌面任务组');
  if (req.action === 'stop') return stop(instance.id);
  if (req.action === 'start') {
    const selectedTasks = resolveChoices(pi, instance, req.tasks);
    if (starting) throw new Error('已有任务正在启动');
    starting = true;
    try {
      return await taskStartService.start({ ...instance, selectedTasks });
    } finally {
      starting = false;
    }
  }
  const [task] = resolveChoices(pi, instance, [req.task]);
  const controller = state.selectedController[instance.id] || pi.controller[0]?.name;
  const resource = state.selectedResource[instance.id] || pi.resource[0]?.name;
  if (
    !instance.isRunning ||
    validateInstanceInputOptions([task], pi, controller, resource, state.globalOptionValues).length ||
    validateInstanceCheckboxCounts([task], pi, controller, resource, state.globalOptionValues).length
  )
    throw new Error('当前任务状态或选项无效');
  const definition =
    getMxuSpecialTask(task.taskName)?.taskDef || resolveCompatTaskDef(pi, task.taskName);
  if (
    !definition ||
    !isTaskCompatible(definition, controller, resource) ||
    !isTaskBackgroundAllowed(task.taskName, isBackgroundModeEnabled(state.globalOptionValues, pi))
  )
    throw new Error('任务与当前桌面运行模式不兼容');
  const pipeline = generateTaskPipelineOverride(
    task,
    pi,
    controller,
    resource,
    state.globalOptionValues,
  );
  if (req.action === 'append')
    return maaService.runTask(instance.id, definition.entry, pipeline, task.id);
  if (
    state.findMaaTaskIdBySelectedTaskId(instance.id, task.id) !== req.job ||
    state.instanceTaskRunStatus[instance.id]?.[task.id] !== 'pending'
  )
    throw new Error('任务已不在等待队列');
  return maaService.overridePipeline(instance.id, req.job, pipeline);
}

export function listenForPanelRequests(stop: (id: string) => Promise<boolean>) {
  return getCurrentWebviewWindow().listen<{ id: string; request: Request }>(
    'web-panel-request',
    async ({ payload }) => {
      if (!(await invoke<boolean>('web_task_accept', { id: payload.id }))) return;
      try {
        const value = await execute(payload.request, stop);
        await invoke('web_task_result', { id: payload.id, value });
      } catch (err) {
        await invoke('web_task_result', { id: payload.id, error: String(err) });
      }
    },
  );
}
