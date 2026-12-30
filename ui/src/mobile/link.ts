import { deriveKeys, type Keys, open, replyAad, seal, utf8ToBytes } from '../shared/crypto';
import type { Mode, Transfer } from '../shared/types';
import { isFinal } from '../shared/types';
import { forget, json, recall, Refused, remember, retrying, rpc, sessionKeys, sleep, takePairingSecret } from './net';
import type { FromWorker, Job, ToWorker } from './worker';

export interface View {
  mode: Mode;
  ends_in: number;
  idle_in: number;
  quick_max: number;
  transfers: Transfer[];
}

export type Phase = 'scan' | 'pairing' | 'refused' | 'on' | 'ended';

interface Task {
  transfer: string;
  job: Job;
  worker?: Worker;
  progress: number;
  error?: string;
  url?: string;
}

const PARALLEL = 2;

/** The page's whole state. One instance, one session, both directions. */
export class Link {
  phase: Phase = 'scan';
  code = '';
  online = false;
  view: View | null = null;
  /** Problem with the last user action. */
  error = '';
  tasks = new Map<string, Task>();
  texts = new Map<string, string>();
  private keys: Keys | null = null;
  private secret = '';
  private chosen = new Map<string, File>(); // file id -> file picked on this page
  private pendingText = new Map<string, string>();
  private socket: WebSocket | null = null;
  private listeners = new Set<() => void>();
  private version = 0;

  subscribe = (f: () => void) => {
    this.listeners.add(f);
    return () => this.listeners.delete(f);
  };
  snapshot = () => this.version;
  private emit() {
    this.version++;
    this.listeners.forEach((f) => f());
  }

  start() {
    const scanned = takePairingSecret();
    const known = recall();
    if (scanned) {
      forget();
      void this.pair(deriveKeys(scanned, 'pair'));
    } else if (known) {
      this.enter(known);
    }
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden && this.phase === 'on' && this.socket?.readyState !== WebSocket.OPEN) this.socket?.close();
    });
  }

  private async pair(keys: Keys) {
    this.phase = 'pairing';
    this.emit();
    try {
      const r = await json(keys, '/api/v1/pair/exchange', {});
      this.code = String(r.code);
      this.emit();
      const ticket = { id: r.id };
      while (!(await retrying(() => json(keys, '/api/v1/pair/status', ticket))).approved) await sleep(1000);
      const { secret } = await json(keys, '/api/v1/pair/claim', ticket);
      remember(String(secret));
      this.enter(String(secret));
    } catch {
      this.phase = 'refused';
      this.emit();
    }
  }

  private enter(secret: string) {
    this.secret = secret;
    this.keys = sessionKeys(secret);
    this.phase = 'on';
    this.emit();
    void this.follow(this.keys);
  }

  private async follow(keys: Keys) {
    for (let wait = 500; this.phase === 'on'; wait = Math.min(wait * 2, 5000)) {
      if (await this.listen(keys)) wait = 500;
      this.online = false;
      this.emit();
      // Ask whether the session still exists; only a clear answer ends it.
      await rpc(keys, { op: 'offset', id: '', file: '' }).catch((e: unknown) => {
        if (e instanceof Refused && e.code === 'session_ended') this.end();
      });
      await sleep(wait);
    }
  }

  /** Resolves when the socket closes; true if it had worked. */
  private listen(keys: Keys): Promise<boolean> {
    return new Promise((resolve) => {
      const path = '/api/v1/ws';
      const ws = new WebSocket(`${location.origin.replace(/^http/, 'ws')}${path}`);
      ws.binaryType = 'arraybuffer';
      this.socket = ws;
      const hello = seal(keys.toPc, utf8ToBytes(path), new Uint8Array());
      let seq = 0;
      ws.onopen = () => ws.send(hello.body as BufferSource);
      ws.onmessage = (e: MessageEvent<ArrayBuffer>) => {
        try {
          const plain = open(keys.toPhone, replyAad(path, hello.nonce, seq++), new Uint8Array(e.data));
          this.view = JSON.parse(new TextDecoder().decode(plain)) as View;
          this.online = true;
          this.advance(this.view);
          this.emit();
        } catch {
          ws.close(); // altered, dropped or reordered
        }
      };
      ws.onclose = () => resolve(seq > 0);
    });
  }

  private end() {
    forget();
    this.keys = null;
    this.secret = '';
    this.phase = 'ended';
    this.view = null;
    for (const t of this.tasks.values()) {
      t.worker?.terminate();
      if (t.url) URL.revokeObjectURL(t.url);
    }
    this.tasks.clear();
    this.texts.clear();
    this.chosen.clear();
    this.socket?.close();
    this.emit();
  }

  /** Reacts to decisions made on the PC. */
  private advance(v: View) {
    for (const t of v.transfers) {
      if (t.dir === 'to_pc' && t.state === 'active') {
        const text = this.pendingText.get(t.id);
        if (text !== undefined) {
          this.pendingText.delete(t.id);
          void this.act({ op: 'put_text', id: t.id, text });
        }
        for (const f of t.files) {
          const blob = this.chosen.get(f.id);
          if (blob && f.state === 'active' && !this.tasks.has(f.id)) this.enqueue(t, f.id, f.size, blob);
        }
      }
      for (const f of [...t.files, ...(t.zip ? [t.zip] : [])]) {
        const task = this.tasks.get(f.id);
        if (task?.worker && (t.paused || t.state === 'active')) this.tell(task, { paused: t.paused });
        if (task && !task.url && (isFinal(t.state) || f.state === 'cancelled')) this.drop(f.id);
        if (isFinal(f.state)) this.chosen.delete(f.id);
      }
    }
    this.pump();
  }

  private tell(task: Task, m: ToWorker) {
    task.worker?.postMessage(m);
  }
  private drop(file: string) {
    const task = this.tasks.get(file);
    // A verified download is about to hand over its blob; everything else can stop now.
    if (!task || (!task.job.blob && task.progress >= task.job.size)) return;
    task.worker?.terminate();
    this.tasks.delete(file);
  }

  private enqueue(t: Transfer, file: string, size: number, blob?: Blob) {
    const job: Job = { secret: this.secret, id: t.id, file, size, chunk: t.chunk, ...(blob ? { blob } : {}) };
    this.tasks.set(file, { transfer: t.id, job, progress: 0 });
    this.pump();
  }

  private pump() {
    const all = [...this.tasks.values()];
    let running = all.filter((t) => t.worker).length;
    for (const task of all) {
      if (running >= PARALLEL) return;
      if (task.worker || task.url || task.error) continue;
      running++;
      const w = new Worker('/worker.js');
      task.worker = w;
      const finish = () => {
        w.terminate();
        delete task.worker;
        this.pump();
        this.emit();
      };
      w.onerror = () => {
        task.error = 'internal';
        finish();
      };
      w.onmessage = (e: MessageEvent<FromWorker>) => {
        const m = e.data;
        if ('progress' in m) {
          task.progress = m.progress;
          return this.emit();
        }
        if ('error' in m) task.error = m.error;
        else if (m.blob) task.url = URL.createObjectURL(m.blob);
        else this.tasks.delete(task.job.file);
        finish();
      };
      this.tell(task, { job: task.job });
    }
  }

  // -------------------------------------------------------------- user actions

  async act(msg: Record<string, unknown>): Promise<Record<string, unknown> | null> {
    if (!this.keys) return null;
    const keys = this.keys;
    this.error = '';
    try {
      return await rpc(keys, msg);
    } catch (e) {
      this.error = e instanceof Refused ? e.code : 'interrupted';
      if (this.error === 'session_ended') this.end();
      return null;
    } finally {
      this.emit();
    }
  }

  async offer(files: File[]): Promise<boolean> {
    const r = await this.act({ op: 'offer', files: files.map((f) => ({ name: f.name, size: f.size })) });
    const ids = (r?.files ?? []) as string[];
    ids.forEach((id, i) => this.chosen.set(id, files[i]!));
    if (this.view) this.advance(this.view); // the PC may have decided before this answer arrived
    return r !== null;
  }
  async offerText(text: string): Promise<boolean> {
    const r = await this.act({ op: 'offer_text', size: utf8ToBytes(text).length });
    if (r) this.pendingText.set(String(r.id), text);
    if (this.view) this.advance(this.view);
    return r !== null;
  }
  async showText(id: string) {
    const r = await this.act({ op: 'get_text', id });
    if (typeof r?.text === 'string') this.texts.set(id, r.text);
    this.emit();
  }
  async accept(t: Transfer) {
    if ((await this.act({ op: 'accept', id: t.id })) && t.kind === 'text') await this.showText(t.id);
  }
  download(t: Transfer, file: string, size: number) {
    this.tasks.delete(file);
    this.enqueue(t, file, size);
  }
  has = (file: string) => this.chosen.has(file);
  /** After a reload the page lost its File objects; the user picks the same file again. */
  reselect(t: Transfer, file: string, picked: File): boolean {
    const f = t.files.find((x) => x.id === file);
    const same = f && f.size === picked.size && f.name.normalize('NFC') === picked.name.normalize('NFC');
    if (!same) return false;
    this.chosen.set(file, picked);
    this.tasks.delete(file);
    this.enqueue(t, file, f.size, picked);
    return true;
  }
  retry(file: string) {
    const task = this.tasks.get(file);
    if (task) delete task.error;
    this.pump();
    this.emit();
  }
  async disconnect() {
    await this.act({ op: 'disconnect' });
    this.end();
  }
}
