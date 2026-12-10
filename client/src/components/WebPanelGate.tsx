import { useEffect, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

export function WebPanelGate({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const [state, setState] = useState<'loading' | 'pair' | 'ready' | 'unavailable'>('loading');
  const [code, setCode] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const secure =
    location.protocol === 'https:' || ['localhost', '127.0.0.1', '[::1]'].includes(location.hostname);
  const check = async () => {
    try {
      const resp = await fetch('/api/heartbeat', { cache: 'no-store' });
      if (resp.status === 401) {
        setState('pair');
        return;
      }
      if (resp.ok && (await resp.json()).ok) {
        setState('ready');
        return;
      }
    } catch {
      /* A static Vite development preview can run independently. */
    }
    setState(import.meta.env.DEV && secure ? 'ready' : 'unavailable');
  };
  useEffect(() => {
    if (secure) void check();
    const end = () => {
      setCode('');
      setError('');
      setState('pair');
    };
    const saveError = (e: Event) => setError((e as CustomEvent<string>).detail);
    window.addEventListener('panel-session-ended', end);
    window.addEventListener('panel-save-error', saveError);
    return () => {
      window.removeEventListener('panel-session-ended', end);
      window.removeEventListener('panel-save-error', saveError);
    };
  }, [secure]);
  if (secure && state === 'ready')
    return (
      <>
        {children}
        {error && (
          <button
            role="alert"
            className="fixed bottom-4 left-4 z-50 rounded bg-bg-secondary p-3 text-text-primary"
            onClick={() => setError('')}
          >
            {error} ×
          </button>
        )}
      </>
    );
  if (secure && state === 'loading') return null;
  return (
    <main className="min-h-screen grid place-items-center bg-bg-primary text-text-primary">
      <form
        className="w-full max-w-sm space-y-4 p-6"
        onSubmit={async (event) => {
          event.preventDefault();
          if (!secure || busy) return;
          if (state === 'unavailable') {
            await check();
            return;
          }
          setBusy(true);
          try {
            const res = await fetch('/api/pair', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ code: code.trim() }),
            });
            setCode('');
            if (!res.ok) throw new Error();
            location.reload();
          } catch {
            setError(t('webserver.pairError'));
          } finally {
            setBusy(false);
          }
        }}
      >
        <h1 className="text-xl font-semibold">{t('webserver.pairTitle')}</h1>
        {!secure ? (
          <p>{t('webserver.httpsRequired')}</p>
        ) : state === 'unavailable' ? (
          <>
            <p>{t('webserver.unavailable')}</p>
            <button>{t('webserver.retry')}</button>
          </>
        ) : (
          <>
            <label className="block">
              {t('webserver.pairPrompt')}
              <input
                className="mt-2 w-full rounded border p-2 font-mono bg-bg-secondary"
                value={code}
                onChange={(e) => setCode(e.target.value)}
                autoComplete="one-time-code"
                autoCapitalize="none"
                spellCheck={false}
                maxLength={10}
                required
              />
            </label>
            <button
              className="rounded bg-accent px-4 py-2 text-on-accent"
              disabled={busy || code.trim().length !== 10}
            >
              {t('webserver.pair')}
            </button>
          </>
        )}
        {error && <p role="alert">{error}</p>}
      </form>
    </main>
  );
}
