import { StrictMode, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { createRoot } from 'react-dom/client';
import '../shared/base.css';
import { bytes, duration } from '../shared/format';
import { errorText, type Lang, type T, translator } from '../shared/i18n';
import type { FileView, Transfer } from '../shared/types';
import { isFinal } from '../shared/types';
import { Logo, PlainText, Status, ThemeButton, useTheme } from '../shared/ui';
import { Link } from './link';
import './mobile.css';

const link = new Link();
link.start();

const BIG = 100e6;

function App() {
  useSyncExternalStore(link.subscribe, link.snapshot);
  const [lang, setLang] = useState<Lang>(() => (sessionStorage.getItem('lang') === 'en' ? 'en' : 'vi'));
  const t = translator(lang);
  const [choice, setChoice] = useState(() => localStorage.getItem('theme') ?? 'system');
  const { theme, system } = useTheme(choice);
  // Going back to what the phone itself uses means following the phone again.
  const switchTheme = (next: 'light' | 'dark') => {
    const saved = next === system ? 'system' : next;
    setChoice(saved);
    localStorage.setItem('theme', saved);
  };
  const themeButton = <ThemeButton theme={theme} t={t} onSwitch={switchTheme} />;
  useEffect(() => {
    document.documentElement.lang = lang;
    sessionStorage.setItem('lang', lang);
  }, [lang]);
  // Leaving the page would lose running transfers.
  const busy = [...link.tasks.values()].some((x) => x.worker || x.url);
  useEffect(() => {
    if (!busy) return;
    const ask = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener('beforeunload', ask);
    return () => removeEventListener('beforeunload', ask);
  }, [busy]);

  const other = (
    <button className="quiet" onClick={() => setLang(lang === 'vi' ? 'en' : 'vi')}>
      {t('lang_other')}
    </button>
  );
  if (link.phase !== 'on') {
    const [title, body] = {
      scan: [t('m_scan_title'), t('m_scan')],
      pairing: [t('m_pairing'), link.code && t('m_code')],
      refused: [t('m_refused_title'), t('m_refused')],
      ended: [t('m_ended_title'), t('m_ended')],
    }[link.phase];
    return (
      <main className="center">
        <div className="corner">{themeButton}</div>
        <Logo size={72} />
        <h1>{title}</h1>
        {link.phase === 'pairing' && link.code && <div className="code" data-testid="code">{link.code}</div>}
        <p className="dim" role="status">{body}</p>
        {other}
      </main>
    );
  }
  return <Connected t={t} lang={lang} other={other} themeButton={themeButton} />;
}

function Connected({ t, lang, other, themeButton }: { t: T; lang: Lang; other: React.ReactNode; themeButton: React.ReactNode }) {
  const v = link.view;
  const [files, setFiles] = useState<File[]>([]);
  const [writing, setWriting] = useState(false);
  const [text, setText] = useState('');
  const photos = useRef<HTMLInputElement>(null);
  const any = useRef<HTMLInputElement>(null);
  const pick = (e: React.ChangeEvent<HTMLInputElement>) => {
    const list = [...(e.target.files ?? [])];
    e.target.value = '';
    setFiles((old) => [...old, ...list]);
  };
  const quick = location.protocol === 'http:';
  return (
    <>
      <header>
        <Logo />
        <div className="grow">
          <strong>Packet Link</strong>
          <p className={link.online ? 'ok small' : 'dim small'} role="status">{link.online ? t('m_connected') : t('m_reconnecting')}</p>
        </div>
        <button className="danger" onClick={() => void link.disconnect()}>{t('disconnect')}</button>
        {themeButton}
      </header>
      <main>
        <p className={quick ? 'warn' : 'dim'}>{t(quick ? 'sec_quick' : 'sec_https')}</p>
        {v && v.ends_in < 300 && <p className="warn">{t('m_expires', { t: duration(v.ends_in) })}</p>}
        {link.error && <p className="bad" role="alert">{errorText(t, link.error)}</p>}

        <input ref={photos} type="file" accept="image/*,video/*" multiple hidden onChange={pick} data-testid="photos" />
        <input ref={any} type="file" multiple hidden onChange={pick} data-testid="files" />
        <div className="actions">
          <button onClick={() => photos.current?.click()}>{t('m_photos')}</button>
          <button onClick={() => any.current?.click()}>{t('m_files')}</button>
          <button onClick={() => setWriting(!writing)} aria-expanded={writing}>{t('text')}</button>
        </div>

        {writing && (
          <section className="card">
            <h2>{t('m_send_text')}</h2>
            <textarea value={text} onChange={(e) => setText(e.target.value)} placeholder={t('text_hint')} aria-label={t('text')} />
            <button
              className="primary"
              disabled={!text}
              onClick={() => void link.offerText(text).then((ok) => { if (ok) { setText(''); setWriting(false); } })}
            >
              {t('send')}
            </button>
          </section>
        )}

        {files.length > 0 && (
          <section className="card" data-testid="review">
            <h2>{t('m_review')}</h2>
            <ul className="list scroll">
              {files.map((f, i) => (
                <li className="row" key={i}>
                  <span className="grow"><span className="name">{f.name}</span> <span className="dim">{bytes(f.size, lang)}</span></span>
                  <button onClick={() => setFiles(files.filter((_, n) => n !== i))} aria-label={`${t('remove')} ${f.name}`}>{t('remove')}</button>
                </li>
              ))}
            </ul>
            <p className="dim">{t('m_ios_note')} {t('m_keep_open')}</p>
            <button className="primary" onClick={() => void link.offer(files).then((ok) => { if (ok) setFiles([]); })}>
              {t('send')} · {t('n_files', { n: files.length })} · {bytes(files.reduce((a, f) => a + f.size, 0), lang)}
            </button>
          </section>
        )}

        <h2>{t('m_activity')}</h2>
        {!v?.transfers.length && <p className="dim">{t('m_empty')}</p>}
        {v?.transfers.map((x) => <Card key={x.id} x={x} t={t} lang={lang} quickMax={v.quick_max} />)}
        <footer>{other}</footer>
      </main>
    </>
  );
}

function Card({ x, t, lang, quickMax }: { x: Transfer; t: T; lang: Lang; quickMax: number }) {
  const incoming = x.dir === 'to_phone';
  const text = link.texts.get(x.id);
  const quick = location.protocol === 'http:';
  const saved = x.files.some((f) => link.tasks.get(f.id)?.url) || (x.zip && link.tasks.get(x.zip.id)?.url);
  const zippable = incoming && x.state === 'active' && x.files.filter((f) => f.state === 'active').length > 1 && !x.zip && (!quick || x.size < quickMax);
  return (
    <section className="card" data-testid={`card-${x.kind}-${x.dir}`}>
      <div className="row spread">
        <h2>{x.kind === 'text' ? t('text') : t('n_files', { n: x.files.length })} · {bytes(x.size, lang)}</h2>
        <span className="dim">{t(x.dir)}</span>
      </div>
      <Status x={x} t={t} lang={lang} />
      {x.kind === 'files' && (
        <ul className="list scroll">
          {x.files.map((f) => <Row key={f.id} x={x} f={f} t={t} lang={lang} quickMax={quickMax} />)}
          {x.zip && <Row x={x} f={x.zip} t={t} lang={lang} quickMax={quickMax} />}
        </ul>
      )}
      {text !== undefined && <PlainText text={text} t={t} />}
      <div className="row">
        {incoming && x.state === 'offered' && (
          <>
            <button className="primary grow" onClick={() => void link.accept(x)}>{t('accept')}</button>
            <button className="grow" onClick={() => void link.act({ op: 'reject', id: x.id })}>{t('reject')}</button>
          </>
        )}
        {incoming && x.kind === 'text' && x.state === 'active' && text === undefined && (
          <button className="primary" onClick={() => void link.showText(x.id)}>{t('m_view_text')}</button>
        )}
        {zippable && <button onClick={() => void link.act({ op: 'zip', id: x.id })}>{t('m_download_all')}</button>}
        {x.kind === 'files' && x.state === 'active' && (
          <button onClick={() => void link.act({ op: 'pause', id: x.id, paused: !x.paused })}>{t(x.paused ? 'resume' : 'pause')}</button>
        )}
        {!isFinal(x.state) && !(incoming && x.state === 'offered') && (
          <button className="danger" onClick={() => void link.act({ op: 'cancel', id: x.id })}>{t('cancel')}</button>
        )}
      </div>
      {saved && <p className="dim">{t('m_save_hint')}</p>}
    </section>
  );
}

function Row({ x, f, t, lang, quickMax }: { x: Transfer; f: FileView; t: T; lang: Lang; quickMax: number }) {
  const [wrong, setWrong] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const task = link.tasks.get(f.id);
  const quick = location.protocol === 'http:';
  const incoming = x.dir === 'to_phone';
  const can = incoming && x.state === 'active' && (f.state === 'active' || (!quick && f.state === 'done'));
  const lost = !incoming && x.state === 'active' && f.state === 'active' && !link.has(f.id);
  return (
    <li>
      <div className="row">
        <span className="grow">
          <span className="name">{f.name}</span> <span className="dim">{bytes(f.size, lang)}</span>
        </span>
        {task?.url && <a className="btn primary" href={task.url} download={f.name}>{t('m_save')}</a>}
        {can && !task && quick && f.size <= quickMax && <button className="primary" onClick={() => link.download(x, f.id, f.size)}>{t('m_download')}</button>}
        {can && !quick && <a className="btn primary" href={`/api/v1/transfers/${x.id}/files/${f.id}/download`} download={f.name}>{t('m_download')}</a>}
        {task?.error && <button onClick={() => link.retry(f.id)}>{t('retry')}</button>}
      </div>
      {f.state === 'preparing' && <p className="dim">{t('m_making_zip')}</p>}
      {can && quick && f.size > quickMax && <p className="warn">{t('m_too_big', { n: bytes(quickMax, lang) })}</p>}
      {can && quick && !task && f.size > BIG && f.size <= quickMax && <p className="warn">{t('m_big')}</p>}
      {task?.worker && (
        <>
          <progress max={Math.max(f.size, 1)} value={task.progress} aria-label={f.name} />
          <p className="dim">{t(incoming ? 'm_receiving' : 'st_active')} · {bytes(task.progress, lang)} / {bytes(f.size, lang)}</p>
        </>
      )}
      {f.state === 'done' && <p className={f.verified ? 'ok small' : 'dim'}>{t(f.verified ? 'verified' : 'sent_unconfirmed')}</p>}
      {(f.state === 'cancelled' || f.state === 'failed') && !isFinal(x.state) && <p className="dim">{t(`st_${f.state}`)}</p>}
      {(task?.error || f.error) && <p className="bad">{errorText(t, task?.error ?? f.error ?? '')}</p>}
      {lost && (
        <>
          <p className="warn">{wrong ? t('m_wrong_file') : t('m_reselect')}</p>
          <input ref={input} type="file" hidden data-testid="reselect" onChange={(e) => { const p = e.target.files?.[0]; if (p) setWrong(!link.reselect(x, f.id, p)); e.target.value = ''; }} />
          <button onClick={() => input.current?.click()}>{t('m_reselect_btn')}</button>
        </>
      )}
    </li>
  );
}

createRoot(document.getElementById('root')!).render(<StrictMode><App /></StrictMode>);
