import { invoke } from '@tauri-apps/api/core';
import { resolve } from '@tauri-apps/api/path';
import { randomUUID } from '@/utils/randomUUID';
import { exists, readDir, readFile, remove, rename, writeTextFile } from '@tauri-apps/plugin-fs';
import { parseTree, printParseErrorCode, type ParseError } from 'jsonc-parser';
import { joinPath } from '@/utils/paths';

export interface TaskFile {
  label: string;
  path: string;
}

export interface TaskDocument extends TaskFile {
  original: string;
}

export async function listTaskFiles(): Promise<TaskFile[]> {
  const root = await resolve(await invoke<string>('get_exe_dir'));
  async function scan(relative: string): Promise<TaskFile[]> {
    const directory = joinPath(root, relative);
    const files: TaskFile[] = [];
    for (const entry of await readDir(directory)) {
      if (entry.isSymlink) continue;
      const label = joinPath(relative, entry.name);
      if (entry.isDirectory) files.push(...(await scan(label)));
      else if (entry.isFile && /\.jsonc?$/i.test(entry.name))
        files.push({ label, path: joinPath(root, label) });
    }
    return files;
  }
  const files: TaskFile[] = [];
  for (const folder of ['tasks', 'options', 'resource/pipeline']) {
    if (await exists(joinPath(root, folder))) {
      files.push(...(await scan(folder)).sort((a, b) => a.label.localeCompare(b.label)));
    }
  }
  const manifest = joinPath(root, 'interface.json');
  if (await exists(manifest)) files.push({ label: 'interface.json', path: manifest });
  return files;
}

async function readOriginal(path: string): Promise<string> {
  return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await readFile(path));
}

export async function openTaskFile(file: TaskFile): Promise<TaskDocument> {
  return { ...file, original: await readOriginal(file.path) };
}

export function editorText(original: string): string {
  return original.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
}

export function validateTaskText(text: string) {
  const errors: ParseError[] = [];
  const root = parseTree(text, errors);
  if (errors.length) {
    const issue = errors[0];
    const prefix = text.slice(0, issue.offset);
    return {
      line: prefix.split('\n').length,
      column: issue.offset - prefix.lastIndexOf('\n'),
      reason: printParseErrorCode(issue.error),
    };
  }
  return root?.type === 'object' ? null : { line: 1, column: 1, reason: 'ObjectExpected' };
}

export class TaskFileConflict extends Error {}

// Stage the complete replacement beside the destination so rename stays on the same volume.
export async function saveTaskFile(
  doc: TaskDocument,
  draft: string,
  target: TaskFile = doc,
): Promise<TaskDocument> {
  if (validateTaskText(draft)) throw new Error('Invalid task JSON');
  const unchanged = draft === editorText(doc.original);
  const newline = doc.original.match(/\r\n|\r|\n/)?.[0] ?? '\n';
  const content = unchanged
    ? doc.original
    : (doc.original.startsWith('\uFEFF') ? '\uFEFF' : '') + draft.replace(/\n/g, newline);
  const tmp = target.path + '.' + randomUUID() + '.tmp';
  // Use a unique sibling and remove only a temporary file we created.
  await writeTextFile(tmp, '', { createNew: true });
  try {
    await writeTextFile(tmp, content, { create: false });
    if (
      doc.path === target.path &&
      (!(await exists(doc.path)) || (await readOriginal(doc.path)) !== doc.original)
    ) {
      throw new TaskFileConflict();
    }
    await rename(tmp, target.path);
  } catch (error) {
    await remove(tmp).catch(() => {});
    throw error;
  }
  return { ...target, original: content };
}
