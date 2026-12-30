/// <reference lib="webworker" />
import { bytesToHex, sha256 } from '../shared/crypto';
import { call, Refused, retrying, rpc, sessionKeys, sleep } from './net';

export interface Job {
  secret: string;
  id: string;
  file: string;
  size: number;
  chunk: number;
  /** Present for uploads. */
  blob?: Blob;
}
export type ToWorker = { job: Job } | { paused: boolean };
export type FromWorker = { progress: number } | { done: true; blob?: Blob } | { error: string };

const scope = self as unknown as DedicatedWorkerGlobalScope;
const say = (m: FromWorker) => scope.postMessage(m);
let paused = false;

async function unpaused<R>(f: () => Promise<R>): Promise<R> {
  for (;;) {
    while (paused) await sleep(200);
    try {
      return await retrying(f);
    } catch (e) {
      if (!(e instanceof Refused && e.code === 'paused')) throw e;
      await sleep(400);
    }
  }
}

async function read(b: Blob, from: number, to: number): Promise<Uint8Array> {
  try {
    return new Uint8Array(await b.slice(from, to).arrayBuffer());
  } catch {
    throw new Refused('file_unreadable');
  }
}

async function upload(j: Job, blob: Blob) {
  const keys = sessionKeys(j.secret);
  const target = { id: j.id, file: j.file };
  const chunks = Math.ceil(j.size / j.chunk);
  const at = (n: number) => Math.min(n * j.chunk, j.size);
  for (;;) {
    // What the PC already has must hash to the same value as this file's beginning.
    const have = await retrying(() => rpc(keys, { op: 'offset', ...target }));
    let next = have.next as number;
    let hash = sha256.create();
    for (let n = 0; n < next; n++) hash.update(await read(blob, at(n), at(n + 1)));
    if (next > 0 && bytesToHex(hash.clone().digest()) !== have.sha256) {
      await rpc(keys, { op: 'restart', ...target });
      next = 0;
      hash = sha256.create();
    }
    for (let n = next; n < chunks; n++) {
      const data = await read(blob, at(n), at(n + 1));
      hash.update(data);
      await unpaused(() => call(keys, `/api/v1/transfers/${j.id}/files/${j.file}/chunks/${n}`, data));
      say({ progress: at(n + 1) });
    }
    try {
      await retrying(() => rpc(keys, { op: 'complete', ...target, sha256: bytesToHex(hash.digest()) }));
      return say({ done: true });
    } catch (e) {
      if (!(e instanceof Refused && e.code === 'hash_mismatch')) throw e;
      await rpc(keys, { op: 'restart', ...target }); // refused after a few attempts, which ends the loop
    }
  }
}

async function download(j: Job) {
  const keys = sessionKeys(j.secret);
  const hash = sha256.create();
  const parts: Blob[] = [];
  for (let n = 0; n * j.chunk < j.size; n++) {
    const data = await unpaused(() => call(keys, `/api/v1/transfers/${j.id}/files/${j.file}/read/${n}`, new Uint8Array()));
    hash.update(data);
    parts.push(new Blob([data as BlobPart])); // lets the browser keep the bytes outside the script heap
    say({ progress: Math.min((n + 1) * j.chunk, j.size) });
  }
  // An empty file has nothing to read, but the PC still compares the hash.
  await retrying(() => rpc(keys, { op: 'received', id: j.id, file: j.file, sha256: bytesToHex(hash.digest()) }));
  say({ done: true, blob: new Blob(parts, { type: 'application/octet-stream' }) });
}

scope.onmessage = (e: MessageEvent<ToWorker>) => {
  if ('paused' in e.data) {
    paused = e.data.paused;
    return;
  }
  const j = e.data.job;
  (j.blob ? upload(j, j.blob) : download(j)).catch((err: unknown) => say({ error: err instanceof Refused ? err.code : 'interrupted' }));
};
