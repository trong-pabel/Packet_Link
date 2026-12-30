import { useLayoutEffect, useState, useSyncExternalStore } from 'react';
import { bytes, duration, eta, moved } from './format';
import { errorText, type T } from './i18n';
import type { Transfer } from './types';

export function Logo({ size = 32 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" aria-hidden="true">
      <rect x="5" y="9" width="34" height="34" rx="9" fill="#4c3fd6" />
      <rect x="25" y="21" width="34" height="34" rx="9" fill="#a79fff" />
      <path d="M25 30a9 9 0 0 1 9-9h5v13a9 9 0 0 1-9 9h-5z" fill="#fff" />
    </svg>
  );
}

const systemDark = matchMedia('(prefers-color-scheme: dark)');
const watchSystem = (changed: () => void) => {
  systemDark.addEventListener('change', changed);
  return () => systemDark.removeEventListener('change', changed);
};

export function useTheme(choice: string) {
  const system = useSyncExternalStore(watchSystem, () => systemDark.matches);
  const dark = choice === 'dark' || (choice !== 'light' && system);
  const theme = dark ? 'dark' : 'light';
  useLayoutEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);
  return { theme, system: system ? 'dark' : 'light' } as const;
}

export function ThemeButton({ theme, t, busy, onSwitch }: { theme: 'light' | 'dark'; t: T; busy?: boolean; onSwitch: (next: 'light' | 'dark') => void }) {
  const next = theme === 'dark' ? 'light' : 'dark';
  const label = t(`switch_to_${next}`);
  return (
    <button type="button" className="theme-toggle" aria-label={label} title={label} aria-disabled={busy || undefined} onClick={() => onSwitch(next)}>
      <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor"
        strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        {next === 'light' ? (
          <>
            <circle cx="12" cy="12" r="4" />
            <path d="M12 2v2m0 16v2M2 12h2m16 0h2M4.9 4.9l1.4 1.4m11.4 11.4 1.4 1.4m0-14.2-1.4 1.4M6.3 17.7l-1.4 1.4" />
          </>
        ) : (
          <path d="M20.9 13.4A9 9 0 0 1 10.6 3.1a9 9 0 1 0 10.3 10.3Z" />
        )}
      </svg>
    </button>
  );
}

/** Received text is only ever a text node. */
export function PlainText({ text, t }: { text: string; t: T }) {
  const [state, setState] = useState<'' | 'copied' | 'text_manual'>('');
  const copy = () => {
    if (!navigator.clipboard) return setState('text_manual');
    navigator.clipboard.writeText(text).then(() => setState('copied'), () => setState('text_manual'));
  };
  return (
    <>
      <pre className="plain">{text}</pre>
      <div className="row">
        <button onClick={copy}>{t('copy')}</button>
        <span className="dim" role="status">{state && t(state)}</span>
      </div>
    </>
  );
}

export function Status({ x, t, lang }: { x: Transfer; t: T; lang: string }) {
  const left = eta(x);
  const ready = x.kind === 'files' && x.dir === 'to_phone' && x.state === 'active' && moved(x) === 0;
  return (
    <>
      {x.kind === 'files' && (x.state === 'active' || x.state === 'preparing') && <progress max={Math.max(x.size, 1)} value={moved(x)} aria-label={t('st_active')} />}
      <p className="dim" role="status">
        {t(x.paused ? 'st_paused' : ready ? 'st_ready' : `st_${x.state}`)}
        {x.state === 'active' && x.kind === 'files' && ` · ${bytes(moved(x), lang)} / ${bytes(x.size, lang)}`}
        {x.state === 'active' && x.speed > 0 && ` · ${bytes(x.speed, lang)}/s`}
        {x.state === 'active' && left !== null && ` · ${t('left', { t: duration(left) })}`}
      </p>
      {x.error && <p className="bad">{errorText(t, x.error)}</p>}
    </>
  );
}
