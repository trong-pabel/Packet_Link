import { listen } from '@tauri-apps/api/event';
import { StrictMode, useCallback, useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../shared/base.css';
import { bytes, duration } from '../shared/format';
import { errorText, type Key, type Lang, type T, translator } from '../shared/i18n';
import type { Mode, Transfer } from '../shared/types';
import { isFinal } from '../shared/types';
import { Logo, PlainText, Status, ThemeButton, useTheme } from '../shared/ui';
import { type Adapters, call, type HistoryItem, type Info, type Settings, type View } from './api';
import './desktop.css';

const PAGES = ['home', 'send', 'transfers', 'text', 'history', 'settings'] as const;
type Page = (typeof PAGES)[number];

interface Ctx {
  v: View;
  info: Info;
  t: T;
  lang: Lang;
  /** Runs a command and shows its error. */
  run: (cmd: string, args?: Record<string, unknown> | Uint8Array) => Promise<boolean>;
  reload: () => Promise<void>;
  go: (p: Page) => void;
}

/** Counts from the last value sent by the core, which itself only reports changes. */
function useClock(base: number, step: 1 | -1) {
  const [n, setN] = useState(0);
  const [seen, setSeen] = useState(base);
  if (seen !== base) {
    setSeen(base);
    setN(0);
  }
  useEffect(() => {
    const i = setInterval(() => setN((x) => x + 1), 1000);
    return () => clearInterval(i);
  }, [base]);
  return Math.max(0, base + n * step);
}

function App() {
  const [v, setV] = useState<View | null>(null);
  const [info, setInfo] = useState<Info | null>(null);
  const [page, setPage] = useState<Page>('home');
  const [error, setError] = useState('');
  const [hiddenNotice, setHiddenNotice] = useState(0);
  const [closing, setClosing] = useState(false);
  const [themeSaving, setThemeSaving] = useState(false);
  const reload = useCallback(async () => setInfo(await call<Info>('info')), []);
  const run = useCallback(async (cmd: string, args?: Record<string, unknown> | Uint8Array) => {
    setError('');
    try {
      await call(cmd, args);
      return true;
    } catch (e) {
      setError(typeof e === 'string' ? e : 'internal');
      return false;
    }
  }, []);
  useEffect(() => {
    const subs = [
      listen<View>('view', (e) => setV(e.payload)),
      listen<Page>('go', (e) => setPage(e.payload)),
      listen('ask-close', () => setClosing(true)),
    ];
    void call<View>('view').then(setV);
    // eslint-disable-next-line react-hooks/set-state-in-effect -- the state is set after the reply arrives
    void reload();
    return () => subs.forEach((s) => void s.then((off) => off()));
  }, [reload]);
  useEffect(() => {
    const paste = async (e: ClipboardEvent) => {
      const f = [...(e.clipboardData?.files ?? [])].find((x) => x.type === 'image/png');
      if (f && (await run('paste_image', new Uint8Array(await f.arrayBuffer())))) setPage('send');
    };
    addEventListener('paste', paste);
    return () => removeEventListener('paste', paste);
  }, [run]);
  const { theme } = useTheme(info?.settings.theme ?? 'system');
  const lang = info?.settings.lang ?? 'vi';
  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
  if (!v || !info) return null;

  const t = translator(lang);
  const switchTheme = async (next: Settings['theme']) => {
    if (themeSaving) return;
    setThemeSaving(true);
    try {
      if (await run('set_settings', { settings: { ...info.settings, theme: next } })) await reload();
    } finally {
      setThemeSaving(false);
    }
  };
  const c: Ctx = { v, info, t, lang, run, reload, go: setPage };
  const offers = v.transfers.filter((x) => x.dir === 'to_pc' && x.state === 'offered');
  const running = v.transfers.filter((x) => !isFinal(x.state)).length;
  const s = v.share;
  const Body = { home: Home, send: Send, transfers: Transfers, text: Text, history: History, settings: SettingsPage }[page];
  return (
    <div className="shell">
      <nav>
        <div className="row brand"><Logo size={34} /><strong>Packet Link</strong></div>
        {PAGES.map((p) => (
          <button key={p} aria-current={page === p ? 'page' : undefined} onClick={() => setPage(p)}>
            {t(`nav_${p}`)}
            {p === 'transfers' && running > 0 && <span className="badge">{running}</span>}
          </button>
        ))}
        <div className="foot">
          <p className="dim">{t('lan_only')}</p>
          <p className="dim">{t('devices', { n: s?.session ? 1 : 0 })}</p>
          {s?.session && <button className="danger" onClick={() => void run('disconnect')}>{t('disconnect')}</button>}
          {s && <button onClick={() => void run('stop')}>{t('stop')}</button>}
        </div>
      </nav>
      <header className="topbar">
        <ThemeButton theme={theme} t={t} busy={themeSaving} onSwitch={(next) => void switchTheme(next)} />
      </header>
      <main>
        {s && <p className={s.mode === 'quick' ? 'warn' : 'dim'} data-testid="security">{t(`sec_${s.mode}`)}</p>}
        {error && <div className="bad row spread" role="alert"><span className="grow">{errorText(t, error)}</span><button onClick={() => setError('')}>{t('close')}</button></div>}
        {v.notice && v.notice.n > hiddenNotice && (
          <div className="bad row spread" role="alert"><span className="grow">{errorText(t, v.notice.code)}</span><button onClick={() => setHiddenNotice(v.notice!.n)}>{t('close')}</button></div>
        )}
        {(s?.pairing.step === 'pending' || s?.pairing.step === 'approved') && <Pairing c={c} p={s.pairing} />}
        {offers.map((x) => <Offer key={x.id} c={c} x={x} />)}
        <h1>{t(`nav_${page}`)}</h1>
        <Body c={c} />
      </main>
      {closing && <CloseDialog c={c} done={() => setClosing(false)} />}
    </div>
  );
}

function Pairing({ c, p }: { c: Ctx; p: { step: string; code: string; device: string; ip: string; left: number } }) {
  const { t, run } = c;
  const left = useClock(p.left, -1);
  return (
    <section className="card focus" role="alertdialog" aria-label={t('pair_title')}>
      <h2>{t('pair_title')}</h2>
      <p className="dim">{p.device} · {p.ip} · {t('expires_in', { t: duration(left) })}</p>
      <div className="code">{p.code}</div>
      <p>{t(p.step === 'approved' ? 'waiting_phone' : 'pair_d')}</p>
      {p.step === 'pending' && (
        <div className="row">
          <button className="primary" onClick={() => void run('answer', { request: p.code, allow: true })}>{t('allow')}</button>
          <button onClick={() => void run('answer', { request: p.code, allow: false })}>{t('deny')}</button>
        </div>
      )}
    </section>
  );
}

function Offer({ c, x }: { c: Ctx; x: Transfer }) {
  const { t, lang, run, info } = c;
  const [sure, setSure] = useState(false);
  const danger = x.files.some((f) => f.danger);
  const accept = (choose: boolean) => void run('accept', { id: x.id, confirmed: sure, choose });
  return (
    <section className="card focus" data-testid="offer">
      <h2>{t('incoming')}: {x.kind === 'text' ? t('text') : t('n_files', { n: x.files.length })} · {bytes(x.size, lang)}</h2>
      {x.kind === 'files' && (
        <ul className="list scroll">
          {x.files.map((f) => (
            <li key={f.id}><span className="name">{f.name}</span> <span className="dim">{bytes(f.size, lang)}</span>{f.danger && <p className="bad">{t('danger')}</p>}</li>
          ))}
        </ul>
      )}
      {danger && <label className="row"><input type="checkbox" checked={sure} onChange={(e) => setSure(e.target.checked)} />{t('danger_ok')}</label>}
      {x.kind === 'files' && <p className="dim">{t('save_to')}: <span className="name">{info.receive_dir}</span></p>}
      <div className="row">
        <button className="primary" disabled={danger && !sure} onClick={() => accept(false)}>{t('accept')}</button>
        {x.kind === 'files' && <button disabled={danger && !sure} onClick={() => accept(true)}>{t('accept_other')}</button>}
        <button onClick={() => void run('reject', { id: x.id })}>{t('reject')}</button>
      </div>
    </section>
  );
}

function Qr({ rows, label }: { rows: string[]; label: string }) {
  const n = rows.length;
  const d = rows.map((r, y) => [...r].map((m, x) => (m === '1' ? `M${x} ${y}h1v1h-1z` : '')).join('')).join('');
  return (
    <svg className="qr" viewBox={`-4 -4 ${n + 8} ${n + 8}`} role="img" aria-label={label} shapeRendering="crispEdges">
      <rect x="-4" y="-4" width={n + 8} height={n + 8} fill="#fff" />
      <path d={d} fill="#000" />
    </svg>
  );
}

function Home({ c }: { c: Ctx }) {
  const s = c.v.share;
  if (!s) return <Setup c={c} />;
  return s.session ? <Connected c={c} s={s} session={s.session} /> : <Waiting c={c} s={s} />;
}

function Setup({ c }: { c: Ctx }) {
  const { t, info, run, go, reload } = c;
  const [nets, setNets] = useState<Adapters | null>(null);
  const [picked, setPicked] = useState('');
  const [mode, setMode] = useState<Mode>('quick');
  const [port, setPort] = useState(info.settings.port);
  const [other, setOther] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const refresh = useCallback(async () => {
    const a = await call<Adapters>('adapters');
    setNets(a);
    setPicked((p) => (a.ok.some((x) => x.id === p) ? p : a.ok.length === 1 ? a.ok[0]!.id : ''));
  }, []);
  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- the state is set after the reply arrives
    void refresh();
  }, [refresh]);
  const start = async (p: number) => {
    setBusy(true);
    setOther(null);
    try {
      await call('start', { binding: picked, mode, port: p });
      if (p !== info.settings.port) {
        await call('set_settings', { settings: { ...info.settings, port: p } });
        await reload();
      }
    } catch (e) {
      const free = e === 'port_busy' ? await call<number | null>('suggest', { binding: picked, port: p }).catch(() => null) : null;
      if (free) setOther(free);
      else await run('start', { binding: picked, mode, port: p }); // shows the reason
    }
    setBusy(false);
  };
  const noCert = mode === 'https' && !(info.settings.cert_path && info.settings.key_path);
  return (
    <div className="two">
      <section className="card">
        <h2>{t('network')}</h2>
        {nets?.ok.map((n) => (
          <label key={n.id} className="choice">
            <input type="radio" name="net" checked={picked === n.id} onChange={() => setPicked(n.id)} />
            <span><strong>{n.name}</strong> <span className="dim">{t(n.kind)} · {n.ip}/{n.prefix}</span></span>
          </label>
        ))}
        {nets && !nets.ok.length && <div className="warn"><strong>{t('no_network')}</strong><p>{t('no_network_d')}</p></div>}
        {!!nets?.refused.length && (
          <details>
            <summary className="dim">{t('refused_list')} ({nets.refused.length})</summary>
            <ul className="dim">{nets.refused.map((r, i) => <li key={i}>{r.name}: {t(`d_${r.why}` as Key)}</li>)}</ul>
          </details>
        )}
        <div className="row"><button onClick={() => void refresh()}>{t('refresh')}</button></div>
        <label className="row">{t('port')} <input type="number" min={1024} max={65535} value={port} onChange={(e) => setPort(e.target.valueAsNumber || 0)} /></label>
      </section>
      <section className="card">
        <h2>{t('security')}</h2>
        {(['quick', 'https'] as const).map((m) => (
          <label key={m} className="choice">
            <input type="radio" name="mode" checked={mode === m} onChange={() => setMode(m)} />
            <span><strong>{t(`mode_${m}`)}</strong><br /><span className="dim">{t(`mode_${m}_d`)}</span></span>
          </label>
        ))}
        {mode === 'quick' && <p className="warn">{t('sec_quick')}</p>}
        {noCert && <div className="warn row"><span className="grow">{t('need_cert')}</span><button onClick={() => go('settings')}>{t('nav_settings')}</button></div>}
        {other && (
          <div className="warn row"><span className="grow">{t('port_busy_q', { a: port, b: other })}</span>
            <button onClick={() => { setPort(other); void start(other); }}>{t('use_port', { b: other })}</button></div>
        )}
        <button className="primary big" disabled={!picked || noCert || busy} onClick={() => void start(port)}>{t('start')}</button>
        <p className="dim">{t('not_sharing')}</p>
      </section>
    </div>
  );
}

type Share = NonNullable<View['share']>;

function Waiting({ c, s }: { c: Ctx; s: Share }) {
  const { t, run } = c;
  const p = s.pairing;
  const left = useClock(p.step === 'qr' ? p.left : 0, -1);
  const [copied, setCopied] = useState(false);
  return (
    <div className="two">
      <section className="card mid">
        {p.step === 'qr' && left > 0 ? (
          <>
            <h2>{t('scan')}</h2>
            <Qr rows={p.qr} label={t('scan')} />
            <p className="dim" role="timer">{t('expires_in', { t: duration(left) })}</p>
          </>
        ) : (p.step === 'none' || p.step === 'qr') && <h2>{t('qr_expired')}</h2>}
        <button className={p.step === 'qr' && left > 0 ? '' : 'primary'} onClick={() => void run('new_qr')}>{t('new_qr')}</button>
        <p className="dim">{t('scan_d')}</p>
      </section>
      <section className="card">
        <h2>{t('lan_only')}</h2>
        <dl>
          <dt>{t('network')}</dt><dd>{s.adapter} · {t(s.kind)}</dd>
          <dt>IP</dt><dd>{s.ip}/{s.prefix}</dd>
          <dt>{t('port')}</dt><dd>{s.port}</dd>
          <dt>{t('security')}</dt><dd>{t(`sec_${s.mode}_short`)}</dd>
        </dl>
        <div className="row">
          <button onClick={() => void navigator.clipboard.writeText(s.origin).then(() => setCopied(true))}>{t('copy_addr')}</button>
          <span className="dim" role="status">{copied && t('copied')}</span>
        </div>
      </section>
    </div>
  );
}

function Connected({ c, s, session }: { c: Ctx; s: Share; session: NonNullable<Share['session']> }) {
  const { t, v } = c;
  const time = useClock(session.seconds, 1);
  return (
    <>
      <section className="card">
        <h2 className="ok">{t('connected')}</h2>
        <dl className="wide">
          <dt>{t('device')}</dt><dd>{session.device}</dd>
          <dt>IP</dt><dd>{session.ip}</dd>
          <dt>{t('time')}</dt><dd>{duration(time)}</dd>
          <dt>{t('security')}</dt><dd>{t(`sec_${s.mode}_short`)}</dd>
        </dl>
      </section>
      <Send c={c} />
      {v.transfers.slice(0, 4).map((x) => <Card key={x.id} c={c} x={x} />)}
    </>
  );
}

function Send({ c }: { c: Ctx }) {
  const { t, lang, v, run, go } = c;
  const nested = v.queue.some((q) => q.in_folder);
  const [zip, setZip] = useState<boolean | null>(null);
  const asZip = zip ?? nested;
  const total = v.queue.reduce((a, q) => a + q.size, 0);
  const quick = v.share?.mode === 'quick';
  const over = quick && (asZip ? total > v.quick_max : v.queue.some((q) => q.size > v.quick_max));
  return (
    <section className="card">
      <div className="drop">
        <strong>{t('drop')}</strong>
        <div className="row">
          <button onClick={() => void run('pick_files')}>{t('pick_files')}</button>
          <button onClick={() => void run('pick_folder')}>{t('pick_folder')}</button>
          <button onClick={() => go('text')}>{t('text')}</button>
        </div>
        <span className="dim">{t('paste_hint')}</span>
      </div>
      {v.queue.length === 0 ? <p className="dim">{t('queue_empty')}</p> : (
        <>
          <div className="row spread">
            <h2>{t('queue')}: {t('n_files', { n: v.queue.length })} · {bytes(total, lang)}</h2>
            <button onClick={() => void run('queue_remove', { id: null })}>{t('clear')}</button>
          </div>
          <ul className="list scroll" data-testid="queue">
            {v.queue.map((q) => (
              <li key={q.id} className="row">
                <span className="grow"><span className="name">{q.name}</span> <span className="dim">{bytes(q.size, lang)}{q.hidden && ` · ${t('hidden')}`}</span></span>
                <button onClick={() => void run('queue_remove', { id: q.id })} aria-label={`${t('remove')} ${q.name}`}>{t('remove')}</button>
              </li>
            ))}
          </ul>
          <label className="row"><input type="checkbox" checked={asZip} onChange={(e) => setZip(e.target.checked)} />{t('as_zip')}</label>
          {over && <p className="warn">{t('over_quick', { n: bytes(v.quick_max, lang) })}</p>}
          <div className="row">
            <button className="primary" disabled={!v.share?.session} onClick={() => void run('send', { zip: asZip })}>
              {v.share?.session ? t('send_to', { d: v.share.session.device }) : t('send')}
            </button>
            {!v.share?.session && <span className="dim">{t('need_phone')}</span>}
          </div>
        </>
      )}
    </section>
  );
}

function Card({ c, x }: { c: Ctx; x: Transfer }) {
  const { t, lang, run } = c;
  return (
    <section className="card">
      <div className="row spread">
        <h2>{x.kind === 'text' ? t('text') : t('n_files', { n: x.files.length })} · {bytes(x.size, lang)}</h2>
        <span className="dim">{t(x.dir)}</span>
      </div>
      <Status x={x} t={t} lang={lang} />
      {x.files.length > 0 && (
        <ul className="list scroll">
          {[...x.files, ...(x.zip ? [x.zip] : [])].map((f) => (
            <li key={f.id}>
              <div className="row">
                <span className="grow"><span className="name">{f.name}</span> <span className="dim">{bytes(f.size, lang)}</span></span>
                {x.state === 'active' && f.state === 'active' && <button onClick={() => void run('cancel', { id: x.id, file: f.id })}>{t('cancel')}</button>}
              </div>
              {f.state === 'active' && f.done > 0 && <progress max={f.size} value={f.done} aria-label={f.name} />}
              {f.state === 'done' && <p className={f.verified ? 'ok' : 'dim'} title={f.sha256 ?? ''}>{t(f.verified ? 'verified' : 'sent_unconfirmed')}</p>}
              {f.error && <p className="bad">{errorText(t, f.error)}</p>}
            </li>
          ))}
        </ul>
      )}
      {x.text && <PlainText text={x.text} t={t} />}
      <div className="row">
        {x.state === 'active' && x.kind === 'files' && <button onClick={() => void run('pause', { id: x.id, paused: !x.paused })}>{t(x.paused ? 'resume' : 'pause')}</button>}
        {!isFinal(x.state) && !(x.dir === 'to_pc' && x.state === 'offered') && <button className="danger" onClick={() => void run('cancel', { id: x.id, file: null })}>{t('cancel')}</button>}
        {x.dir === 'to_pc' && x.state === 'done' && x.kind === 'files' && <button onClick={() => void run('open_receive_dir')}>{t('open_folder')}</button>}
      </div>
    </section>
  );
}

function Transfers({ c }: { c: Ctx }) {
  const { t, v, run } = c;
  if (!v.transfers.length) return <p className="dim">{t('no_transfers')}</p>;
  return (
    <>
      <div className="row">
        <button onClick={() => void run('clear_finished')}>{t('clear_finished')}</button>
        <button onClick={() => void run('open_receive_dir')}>{t('open_folder')}</button>
      </div>
      {v.transfers.map((x) => <Card key={x.id} c={c} x={x} />)}
    </>
  );
}

function Text({ c }: { c: Ctx }) {
  const { t, v, run } = c;
  const [text, setText] = useState('');
  const got = v.transfers.filter((x) => x.text);
  return (
    <>
      <section className="card">
        <textarea value={text} onChange={(e) => setText(e.target.value)} placeholder={t('text_hint')} aria-label={t('text')} />
        <div className="row">
          <button className="primary" disabled={!text || !v.share?.session} onClick={() => void run('send_text', { text }).then((ok) => ok && setText(''))}>{t('send')}</button>
          {!v.share?.session && <span className="dim">{t('need_phone')}</span>}
        </div>
      </section>
      {got.length > 0 && <h2>{t('text_in')}</h2>}
      {got.map((x) => <section className="card" key={x.id}><PlainText text={x.text!} t={t} /></section>)}
    </>
  );
}

function History({ c }: { c: Ctx }) {
  const { t, lang, info, run } = c;
  const [items, setItems] = useState<HistoryItem[]>([]);
  const load = useCallback(() => call<HistoryItem[]>('history').then(setItems), []);
  useEffect(() => void load(), [load]);
  return (
    <section className="card">
      {!info.settings.history && <p className="dim">{t('history_off')}</p>}
      {info.settings.history && !items.length && <p className="dim">{t('history_empty')}</p>}
      <ul className="list">
        {[...items].reverse().map((h, i) => (
          <li key={i}>
            <span className="name">{h.names.slice(0, 5).join(', ')}{h.names.length > 5 && ' …'}</span>
            <p className="dim">{new Date(h.at * 1000).toLocaleString(lang)} · {t(h.dir)} · {bytes(h.bytes, lang)} · {t(`st_${h.state}`)}</p>
          </li>
        ))}
      </ul>
      {items.length > 0 && <div className="row"><button className="danger" onClick={() => void run('clear_history').then(load)}>{t('history_clear')}</button></div>}
    </section>
  );
}

function NumberField({ label, value, min, max, save }: { label: string; value: number; min: number; max: number; save: (n: number) => void }) {
  const [n, setN] = useState(String(value));
  const commit = () => {
    const x = Math.min(max, Math.max(min, Math.round(Number(n)) || min));
    setN(String(x));
    if (x !== value) save(x);
  };
  return <label className="field"><span className="grow">{label}</span><input type="number" min={min} max={max} value={n} onChange={(e) => setN(e.target.value)} onBlur={commit} /></label>;
}

function SettingsPage({ c }: { c: Ctx }) {
  const { t, info, run, reload } = c;
  const s = info.settings;
  const act = (cmd: string, args?: Record<string, unknown>) => void run(cmd, args).then(reload);
  const set = (patch: Partial<Settings>) => act('set_settings', { settings: { ...s, ...patch } });
  return (
    <>
      <section className="card">
        <h2>{t('s_general')}</h2>
        <label className="field"><span className="grow">{t('s_lang')}</span>
          <select value={s.lang} onChange={(e) => set({ lang: e.target.value as Lang })}><option value="vi">Tiếng Việt</option><option value="en">English</option></select></label>
        <label className="field"><span className="grow">{t('theme')}</span>
          <select value={s.theme} onChange={(e) => set({ theme: e.target.value as Settings['theme'] })}>
            {(['system', 'light', 'dark'] as const).map((x) => <option key={x} value={x}>{t(`theme_${x}`)}</option>)}</select></label>
        <label className="field"><span className="grow">{t('s_close')}</span>
          <select value={s.on_close} onChange={(e) => set({ on_close: e.target.value as Settings['on_close'] })}>
            {(['ask', 'tray', 'exit'] as const).map((x) => <option key={x} value={x}>{t(`s_close_${x}`)}</option>)}</select></label>
        <label className="field"><input type="checkbox" checked={info.autostart} onChange={(e) => act('set_autostart', { on: e.target.checked })} />{t('s_autostart')}</label>
        <label className="field"><input type="checkbox" checked={info.send_to} onChange={(e) => act('set_send_to', { on: e.target.checked })} />{t('s_sendto')}</label>
      </section>
      <section className="card">
        <h2>{t('s_transfer')}</h2>
        <div className="field"><span className="grow">{t('s_receive')}<br /><span className="dim name">{info.receive_dir}</span></span>
          <button onClick={() => act('pick_receive_dir', { reset: false })}>{t('s_change')}</button>
          {s.receive_dir && <button onClick={() => act('pick_receive_dir', { reset: true })}>{t('s_default')}</button>}</div>
        <NumberField label={t('s_bandwidth')} value={s.bandwidth_mb} min={0} max={10000} save={(bandwidth_mb) => set({ bandwidth_mb })} />
        <NumberField label={t('s_chunk')} value={s.chunk_mib} min={1} max={16} save={(chunk_mib) => set({ chunk_mib })} />
        <NumberField label={t('s_quickmax')} value={s.quick_download_max_mib} min={16} max={2048} save={(quick_download_max_mib) => set({ quick_download_max_mib })} />
      </section>
      <section className="card">
        <h2>{t('s_https')}</h2>
        <p className="dim">{t('s_cert_d')}</p>
        {([['s_cert', s.cert_path, false], ['s_key', s.key_path, true]] as const).map(([label, path, key]) => (
          <div className="field" key={label}><span className="grow">{t(label)}<br /><span className="dim name">{path ?? t('none')}</span></span>
            <button onClick={() => act('pick_pem', { key })}>{t('choose')}</button></div>
        ))}
      </section>
      <section className="card">
        <h2>{t('s_privacy')}</h2>
        <label className="field"><input type="checkbox" checked={s.history} onChange={(e) => set({ history: e.target.checked })} />{t('s_history')}</label>
        <label className="field"><input type="checkbox" checked={s.debug} onChange={(e) => set({ debug: e.target.checked })} />{t('s_debug')}</label>
        <div className="row"><button onClick={() => void run('export_diagnostics')}>{t('s_diag')}</button><span className="dim">Packet Link {info.version}</span></div>
      </section>
    </>
  );
}

function CloseDialog({ c, done }: { c: Ctx; done: () => void }) {
  const { t, run } = c;
  const [remember, setRemember] = useState(false);
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  const choose = (exit: boolean) => {
    done();
    void run('close_choice', { exit, remember }).then(c.reload);
  };
  return (
    <dialog ref={ref} onClose={done}>
      <h2>{t('close_title')}</h2>
      <p>{t('close_d')}</p>
      <label className="row"><input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />{t('close_remember')}</label>
      <div className="row">
        <button className="primary" onClick={() => choose(false)}>{t('s_close_tray')}</button>
        <button className="danger" onClick={() => choose(true)}>{t('s_close_exit')}</button>
        <button onClick={done}>{t('cancel')}</button>
      </div>
    </dialog>
  );
}

createRoot(document.getElementById('root')!).render(<StrictMode><App /></StrictMode>);
