import type {
  Instance,
  OptionValue,
  ProjectInterface,
  SchedulePolicy,
  SelectedTask,
} from '@/types/interface';
import { normalizePretaskConfigs } from '@/types/interface';
import { initializeAllOptionValues } from '@/stores/helpers';
import type { SavedTask } from '@/types/config';
import { isDeveloperTask } from '../utils/developerTasks';

type TaskFields = Pick<SavedTask, 'id' | 'taskName' | 'optionValues'>;
export interface TaskChoice {
  id: string;
  taskName: string;
  options: Record<string, OptionValue>;
}
interface SavedChoice extends TaskChoice {
  enabled: boolean;
}
export interface PanelInstance {
  id: string;
  name: string;
  tasks: SavedChoice[];
  schedules: SchedulePolicy[];
}
export interface PanelChange {
  before: PanelInstance | null;
  after: PanelInstance | null;
}

function invalid(): never {
  throw new Error('面板请求与桌面任务定义不符，请刷新或在桌面端编辑。');
}
function record(v: unknown): v is Record<string, unknown> {
  return !!v && typeof v === 'object' && !Array.isArray(v);
}
function safeKey(v: unknown): v is string {
  return (
    typeof v === 'string' &&
    v.length > 0 &&
    v.length <= 256 &&
    !Object.prototype.hasOwnProperty.call(Object.prototype, v) &&
    v !== 'prototype'
  );
}

// Free text is only accepted for game data fields with a restricted alphabet.
const gameText: Record<string, string> = { Redeem_Codes: 'codes', Nav_CustomNpc: 'npc_name' };
function pretaskFor(pi: ProjectInterface, name: string) {
  return normalizePretaskConfigs(pi.pretask)?.find(
    (p) => '__MXU_PRETASK__' + (p.name || p.exec) === name,
  );
}

function optionsFor(pi: ProjectInterface, name: string, supplied: unknown, strict: boolean) {
  if (!record(supplied)) invalid();
  const result: Record<string, OptionValue> = {};
  const task = pi.task.find((t) => t.name === name);
  const pretask = pretaskFor(pi, name);
  const allowed = new Set(
    task?.option ?? pretask?.option?.filter((k) => k === 'StartGameTimeout') ?? [],
  );
  for (const key of allowed) {
    const def = safeKey(key) ? pi.option?.[key] : undefined;
    if (def && 'cases' in def)
      for (const c of def.cases) for (const child of c.option ?? []) allowed.add(child);
  }
  for (const [key, v] of Object.entries(supplied)) {
    const def = allowed.has(key) && safeKey(key) ? pi.option?.[key] : undefined;
    if (!def || !record(v)) {
      if (strict) invalid();
      continue;
    }
    if (def.type === 'switch' && v.type === 'switch' && typeof v.value === 'boolean') {
      result[key] = { type: 'switch', value: v.value };
    } else if (
      (def.type ?? 'select') === 'select' &&
      'cases' in def &&
      v.type === 'select' &&
      typeof v.caseName === 'string' &&
      def.cases.some((c) => c.name === v.caseName)
    ) {
      result[key] = { type: 'select', caseName: v.caseName };
    } else if (
      def.type === 'checkbox' &&
      v.type === 'checkbox' &&
      Array.isArray(v.caseNames) &&
      v.caseNames.every((n) => typeof n === 'string' && def.cases.some((c) => c.name === n)) &&
      new Set(v.caseNames).size === v.caseNames.length &&
      v.caseNames.length <= (def.max_count ?? def.cases.length)
    ) {
      result[key] = { type: 'checkbox', caseNames: [...v.caseNames] };
    } else if (def.type === 'input' && v.type === 'input' && record(v.values)) {
      const values: Record<string, string> = {};
      for (const [field, s] of Object.entries(v.values)) {
        const input = def.inputs.find((i) => i.name === field);
        const textField =
          gameText[key] === field &&
          typeof s === 'string' &&
          s.length <= 2048 &&
          /^[\p{L}\p{N} _，,、;；\r\n-]*$/u.test(s);
        const numeric =
          input?.pipeline_type === 'int' &&
          typeof s === 'string' &&
          /^-?\d{1,9}$/.test(s) &&
          (!input.verify || new RegExp(input.verify).test(s));
        if (
          safeKey(field) &&
          input &&
          !input.password &&
          (!input.input_type || input.input_type === 'text') &&
          typeof s === 'string' &&
          (numeric || textField)
        )
          values[field] = s;
        else if (strict) invalid();
      }
      if (Object.keys(values).length) result[key] = { type: 'input', values };
    } else if (strict) invalid();
  }
  return result;
}

export function taskChoice(pi: ProjectInterface, task: TaskFields): TaskChoice {
  return {
    id: task.id,
    taskName: task.taskName,
    options: optionsFor(pi, task.taskName, task.optionValues, false),
  };
}

export function resolveChoices(
  pi: ProjectInterface,
  instance: Instance,
  choices: TaskChoice[],
  saving = false,
): SelectedTask[] {
  if (!Array.isArray(choices) || choices.length > 512) invalid();
  const seen = new Set<string>();
  return choices.map((c) => {
    if (!c || !safeKey(c.id) || !safeKey(c.taskName) || seen.has(c.id)) invalid();
    seen.add(c.id);
    const old = instance.selectedTasks.find((t) => t.id === c.id);
    const def = pi.task.find((t) => t.name === c.taskName);
    const pretask = pretaskFor(pi, c.taskName);
    if (
      (!old && !/^[A-Za-z0-9_-]{1,128}$/.test(c.id)) ||
      (old && old.taskName !== c.taskName) ||
      (!old && !def && !pretask)
    )
      invalid();
    if (isDeveloperTask(def)) {
      if (saving && old && canonical(taskChoice(pi, old).options) === canonical(c.options)) return old;
      invalid();
    }
    const optionValues = old
      ? { ...old.optionValues }
      : initializeAllOptionValues(def?.option ?? pretask?.option ?? [], pi.option ?? {});
    for (const [key, value] of Object.entries(optionsFor(pi, c.taskName, c.options, true))) {
      const previous = optionValues[key];
      optionValues[key] =
        value.type === 'input' && previous?.type === 'input'
          ? { ...previous, values: { ...previous.values, ...value.values } }
          : value;
    }
    return { expanded: false, ...old, id: c.id, taskName: c.taskName, enabled: true, optionValues };
  });
}

export function projectInstance(
  pi: ProjectInterface,
  id: string,
  name: string,
  tasks: SavedTask[],
  schedules?: SchedulePolicy[],
): PanelInstance {
  return {
    id,
    name,
    tasks: tasks.map((t) => ({ ...taskChoice(pi, t), enabled: t.enabled })),
    schedules: schedules ?? [],
  };
}
function schedulesFrom(list: SchedulePolicy[]): SchedulePolicy[] {
  if (!Array.isArray(list) || list.length > 128) invalid();
  const seen = new Set<string>();
  return list.map((s) => {
    if (
      !s ||
      !safeKey(s.id) ||
      seen.has(s.id) ||
      typeof s.name !== 'string' ||
      s.name.length > 256 ||
      typeof s.enabled !== 'boolean' ||
      !Array.isArray(s.weekdays) ||
      s.weekdays.length > 7 ||
      !s.weekdays.every((d) => Number.isInteger(d) && d >= 0 && d <= 6) ||
      !Array.isArray(s.times) ||
      s.times.length > 1440 ||
      !s.times.every((t) => typeof t === 'string' && /^([01]\d|2[0-3]):[0-5]\d$/.test(t))
    )
      invalid();
    seen.add(s.id);
    return {
      id: s.id,
      name: s.name,
      enabled: s.enabled,
      weekdays: [...new Set(s.weekdays)],
      times: [...new Set(s.times)].sort(),
    };
  });
}

// Rust JSON objects may arrive with keys in a different order.
function canonical(value: unknown): string {
  return JSON.stringify(value, (_key, v) =>
    record(v)
      ? Object.fromEntries(
          Object.keys(v)
            .sort()
            .map((k) => [k, v[k]]),
        )
      : v,
  );
}

export function applyPanelChanges(
  pi: ProjectInterface,
  instances: Instance[],
  changes: PanelChange[],
  controllers: Record<string, string>,
) {
  if (!Array.isArray(changes) || changes.length > 256) invalid();
  const result = new Map(instances.map((i) => [i.id, i]));
  const seen = new Set<string>();
  for (const { before, after } of changes) {
    const id = before?.id ?? after?.id;
    if (!safeKey(id) || seen.has(id)) invalid();
    seen.add(id);
    const existing = result.get(id);
    const current = existing
      ? projectInstance(pi, id, existing.name, existing.selectedTasks, existing.schedulePolicies)
      : null;
    if (canonical(current) !== canonical(before)) throw new Error('桌面配置已更新，请刷新面板后重试。');
    if (!after) {
      if (!existing || existing.isRunning) invalid();
      result.delete(id);
      continue;
    }
    if (
      after.id !== id ||
      typeof after.name !== 'string' ||
      after.name.length > 256 ||
      (!existing && !/^[A-Za-z0-9_-]{1,128}$/.test(id))
    )
      invalid();
    const original =
      existing ?? ({ id, name: after.name, isRunning: false, selectedTasks: [] } as Instance);
    const resolved = resolveChoices(pi, original, after.tasks, true);
    const controller = controllers[original.id] || original.controllerName || pi.controller[0]?.name;
    result.set(id, {
      ...original,
      name: after.name,
      selectedTasks: resolved.map((task, i) => {
        const enabled = after.tasks[i].enabled;
        if (
          typeof enabled !== 'boolean' ||
          (isDeveloperTask(pi.task.find((d) => d.name === task.taskName)) && task.enabled !== enabled)
        )
          invalid();
        return {
          ...task,
          enabled,
          enabledByController: controller
            ? { ...task.enabledByController, [controller]: enabled }
            : task.enabledByController,
        };
      }),
      schedulePolicies: schedulesFrom(after.schedules),
    });
  }
  if (instances.length && !result.size) throw new Error('请保留至少一个任务组');
  return [...result.values()];
}
