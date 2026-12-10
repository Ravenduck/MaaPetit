import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FileCode2, X } from 'lucide-react';
import { documentDir, join, sep } from '@tauri-apps/api/path';
import { ask, save } from '@tauri-apps/plugin-dialog';
import { ModalPortal, useModalFocusTrap } from '../ui/Modal';
import {
  editorText,
  listTaskFiles,
  openTaskFile,
  saveTaskFile,
  TaskFileConflict,
  validateTaskText,
  type TaskDocument,
  type TaskFile,
} from '@/services/taskFiles';

const button =
  'rounded-lg border border-border px-3 py-1.5 text-sm text-text-primary hover:bg-bg-hover disabled:opacity-50';

function TaskFileEditor({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [files, setFiles] = useState<TaskFile[]>([]);
  const [doc, setDoc] = useState<TaskDocument | null>(null);
  const [draft, setDraft] = useState('');
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const pane = useRef<HTMLDivElement>(null);
  const lock = useRef(false);
  const dirty = doc !== null && draft !== editorText(doc.original);

  useEffect(() => {
    let active = true;
    (async () => {
      const list = await listTaskFiles();
      if (!active) return;
      setFiles(list);
      if (list.length) {
        const first = await openTaskFile(list[0]);
        if (active) {
          setDoc(first);
          setDraft(editorText(first.original));
        }
      }
    })()
      .catch((e) => {
        if (active) setError(String(e));
      })
      .finally(() => {
        if (active) setBusy(false);
      });
    return () => {
      active = false;
    };
  }, []);

  async function perform(action: () => Promise<void>) {
    if (busy || lock.current) return;
    lock.current = true;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      await action();
    } catch (e) {
      setError(e instanceof TaskFileConflict ? t('taskFiles.conflict') : String(e));
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  const discard = () =>
    !dirty || ask(t('taskFiles.discard'), { title: t('taskFiles.title'), kind: 'warning' });
  const close = () => {
    if (!lock.current && !dirty) {
      onClose();
      return;
    }
    void perform(async () => {
      if (await discard()) onClose();
    });
  };
  useModalFocusTrap({ containerRef: pane, onEscape: close });

  const selectFile = (path: string) =>
    perform(async () => {
      const file = files.find((f) => f.path === path);
      if (!file || !(await discard())) return;
      const next = await openTaskFile(file);
      setDoc(next);
      setDraft(editorText(next.original));
    });

  const persist = (copy: boolean) =>
    perform(async () => {
      if (!doc) return;
      const issue = validateTaskText(draft);
      if (issue) {
        setError(t('taskFiles.invalid', issue));
        return;
      }
      let target: TaskFile = doc;
      if (copy) {
        const name = doc.path
          .split(/[\\/]/)
          .pop()!
          .replace(/(\.jsonc?)$/i, '-copy$1');
        const defaultPath = await documentDir()
          .then((dir) => join(dir, name))
          .catch(() => name);
        const dest = await save({
          defaultPath,
          filters: [{ name: 'JSON / JSONC', extensions: ['json', 'jsonc'] }],
        });
        if (!dest) return;
        if (!/\.jsonc?$/i.test(dest)) {
          setError(t('taskFiles.extension'));
          return;
        }
        const pathKey = (p: string) => (sep() === '\\' ? p.replace(/\\/g, '/').toLowerCase() : p);
        if (pathKey(dest) === pathKey(doc.path)) {
          setError(t('taskFiles.chooseCopy'));
          return;
        }
        target = files.find((f) => pathKey(f.path) === pathKey(dest)) ?? { path: dest, label: dest };
      }
      const saved = await saveTaskFile(doc, draft, target);
      if (!files.some((f) => f.path === saved.path)) setFiles((old) => [...old, target]);
      setDoc(saved);
      setDraft(editorText(saved.original));
      setNotice(copy ? t('taskFiles.copied', { path: saved.path }) : t('taskFiles.saved'));
    });

  return (
    <ModalPortal>
      <div className="fixed inset-0 z-50 grid place-items-center bg-black/50 p-4">
        <div
          ref={pane}
          role="dialog"
          aria-modal="true"
          aria-label={t('taskFiles.title')}
          className="flex h-[85vh] w-full max-w-4xl flex-col gap-3 rounded-xl border border-border bg-bg-secondary p-5 shadow-xl"
        >
          <header className="flex items-center justify-between gap-2">
            <h2 className="font-semibold text-text-primary">{t('taskFiles.title')}</h2>
            <button
              onClick={close}
              disabled={busy && !!doc}
              aria-label={t('common.close')}
              className={button}
            >
              <X size={16} />
            </button>
          </header>
          <select
            aria-label={t('taskFiles.file')}
            value={doc?.path ?? ''}
            disabled={busy || !files.length}
            onChange={(e) => void selectFile(e.target.value)}
            className="rounded-lg border border-border bg-bg-primary p-2 text-sm text-text-primary"
          >
            {!doc && (
              <option value="">
                {busy ? t('common.loading') : files.length ? t('taskFiles.file') : t('taskFiles.empty')}
              </option>
            )}
            {files.map((f) => (
              <option key={f.path} value={f.path}>
                {f.label}
              </option>
            ))}
          </select>
          <textarea
            aria-label={t('taskFiles.content')}
            spellCheck={false}
            wrap="off"
            disabled={busy || !doc}
            value={draft}
            onChange={(e) => {
              setDraft(e.target.value);
              setError('');
              setNotice('');
            }}
            className="min-h-0 flex-1 resize-none rounded-lg border border-border bg-bg-primary p-3 font-mono text-sm text-text-primary focus:border-accent"
          />
          {error && (
            <p role="alert" className="text-sm text-error break-all">
              {error}
            </p>
          )}
          {notice && (
            <p role="status" className="text-sm text-text-secondary break-all">
              {notice}
            </p>
          )}
          <footer className="flex flex-wrap items-center justify-end gap-2">
            {dirty && (
              <span className="mr-auto text-xs text-text-secondary">{t('taskFiles.unsaved')}</span>
            )}
            <button
              className={button}
              disabled={busy || !doc}
              onClick={() => doc && void selectFile(doc.path)}
            >
              {t('taskFiles.reload')}
            </button>
            <button className={button} disabled={busy || !doc} onClick={() => void persist(true)}>
              {t('taskFiles.saveAs')}
            </button>
            <button
              className="rounded-lg bg-accent px-3 py-1.5 text-sm text-on-accent disabled:opacity-50"
              disabled={busy || !dirty}
              onClick={() => void persist(false)}
            >
              {t('common.save')}
            </button>
          </footer>
        </div>
      </div>
    </ModalPortal>
  );
}

export function TaskFilesSection() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return (
    <section id="section-task-files" className="space-y-3 scroll-mt-6">
      <h2 className="flex items-center gap-2 text-lg font-semibold text-text-primary">
        <FileCode2 className="h-5 w-5 text-accent" />
        {t('taskFiles.title')}
      </h2>
      <p className="text-sm text-text-secondary">{t('taskFiles.hint')}</p>
      <button className={button} onClick={() => setOpen(true)}>
        {t('taskFiles.open')}
      </button>
      {open && <TaskFileEditor onClose={() => setOpen(false)} />}
    </section>
  );
}
