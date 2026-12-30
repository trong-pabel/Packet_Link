import { useState } from 'react';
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

export function useTheme(choice: string) {
  const dark = choice === 'dark' || (choice !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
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
