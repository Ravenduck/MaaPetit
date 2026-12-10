import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { promises as fs } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import {
  editorText,
  listTaskFiles,
  openTaskFile,
  saveTaskFile,
  TaskFileConflict,
  validateTaskText,
} from '../src/services/taskFiles';

let root: string;
vi.mock('@tauri-apps/api/core', () => ({ invoke: () => Promise.resolve(root) }));
vi.mock('@tauri-apps/api/path', () => ({ resolve: (path: string) => Promise.resolve(resolve(path)) }));
vi.mock('@tauri-apps/plugin-fs', () => ({
  exists: async (path: string) =>
    fs.access(path).then(
      () => true,
      () => false,
    ),
  readDir: async (dir: string) =>
    (await fs.readdir(dir, { withFileTypes: true })).map((e) => ({
      name: e.name,
      isDirectory: e.isDirectory(),
      isFile: e.isFile(),
      isSymlink: e.isSymbolicLink(),
    })),
  readFile: (path: string) => fs.readFile(path),
  writeTextFile: (path: string, contents: string, opts: { createNew?: boolean }) =>
    fs.writeFile(path, contents, { flag: opts.createNew ? 'wx' : 'w' }),
  rename: (from: string, to: string) => fs.rename(from, to),
  remove: (path: string) => fs.unlink(path),
}));

const original = '\uFEFF{\r\n  // note\r\n  "count": 1\r\n}\r\n';
beforeEach(async () => {
  root = await fs.mkdtemp(join(tmpdir(), 'maapetit-tasks-'));
  await fs.mkdir(join(root, 'tasks'));
  await fs.writeFile(join(root, 'tasks', 'Daily.json'), original);
});
afterEach(() => fs.rm(root, { recursive: true, force: true }));

describe('bundled task file editor', () => {
  it('discovers task, option, manifest and nested pipeline files', async () => {
    await fs.mkdir(join(root, 'options'));
    await fs.mkdir(join(root, 'resource/pipeline/game'), { recursive: true });
    for (const file of [
      'interface.json',
      'resource/pipeline/game/run.json',
      'options/mode.jsonc',
      'tasks/skip.tmp',
    ])
      await fs.writeFile(join(root, file), '{}');
    expect((await listTaskFiles()).map((f) => f.label)).toEqual([
      'tasks/Daily.json',
      'options/mode.jsonc',
      'resource/pipeline/game/run.json',
      'interface.json',
    ]);
  });
  it('saves edited content, retaining comments, BOM and Windows line endings', async () => {
    const doc = await openTaskFile((await listTaskFiles())[0]);
    const saved = await saveTaskFile(doc, editorText(doc.original).replace('1', '2'));
    expect(await fs.readFile(doc.path, 'utf8')).toBe(original.replace('1', '2'));
    expect(saved.original).toBe(original.replace('1', '2'));
  });
  it('saves an independent copy and detects a conflicting original', async () => {
    const doc = await openTaskFile((await listTaskFiles())[0]);
    await fs.writeFile(doc.path, '{"external":true}');
    await expect(saveTaskFile(doc, '{}')).rejects.toBeInstanceOf(TaskFileConflict);
    expect(await fs.readdir(join(root, 'tasks'))).toEqual(['Daily.json']);
    const copy = await saveTaskFile(doc, editorText(original), {
      label: 'copy',
      path: join(root, 'copy.json'),
    });
    expect(await fs.readFile(copy.path, 'utf8')).toBe(original);
    await saveTaskFile(copy, '{"copy":true}');
    expect(await fs.readFile(doc.path, 'utf8')).toBe('{"external":true}');
  });
  it('reports malformed JSON and refuses to change the original file', async () => {
    expect(validateTaskText('{\n  "a":\n}')).toMatchObject({ line: 3, column: 1 });
    expect(validateTaskText('[]')).toMatchObject({ reason: 'ObjectExpected' });
    const doc = await openTaskFile((await listTaskFiles())[0]);
    await expect(saveTaskFile(doc, '{')).rejects.toThrow();
    expect(await fs.readFile(doc.path, 'utf8')).toBe(original);
  });
});
