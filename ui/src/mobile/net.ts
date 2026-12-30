import { bytesToHex, deriveKeys, hexToBytes, type Keys, open, replyAad, seal, utf8ToBytes } from '../shared/crypto';

/** An answer from the PC, as opposed to a connection problem. */
export class Refused extends Error {
  constructor(readonly code: string) {
    super(code);
  }
}

export async function call(keys: Keys, path: string, msg: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
  const { nonce, body } = seal(keys.toPc, utf8ToBytes(path), msg);
  const res = await fetch(path, { method: 'POST', body: body as BufferSource, cache: 'no-store', ...(signal ? { signal } : {}) });
  if (!res.ok) {
    const e = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Refused(e?.error ?? 'internal');
  }
  return open(keys.toPhone, replyAad(path, nonce), new Uint8Array(await res.arrayBuffer()));
}

export async function json(keys: Keys, path: string, msg: unknown): Promise<Record<string, unknown>> {
  return JSON.parse(new TextDecoder().decode(await call(keys, path, utf8ToBytes(JSON.stringify(msg)))));
}

export async function rpc(keys: Keys, msg: Record<string, unknown>): Promise<Record<string, unknown>> {
  const r = await json(keys, '/api/v1/rpc', msg);
  if (typeof r.error === 'string') throw new Refused(r.error);
  return (r.ok ?? {}) as Record<string, unknown>;
}

export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** Retries connection problems with growing pauses; a refusal by the PC is final. */
export async function retrying<R>(f: () => Promise<R>, stop?: AbortSignal): Promise<R> {
  for (let i = 0; ; i++) {
    try {
      return await f();
    } catch (e) {
      const transient = !(e instanceof Refused) || e.code === 'busy' || e.code === 'interrupted';
      if (!transient || i >= 8 || stop?.aborted) throw e;
      await sleep(Math.min(500 * 2 ** i, 8000) * (0.75 + Math.random() / 2));
    }
  }
}

// The session secret lives in this tab only, so that iOS reloading the page does not end the session.
// The secret from the QR code is never stored.
const SLOT = 'packetlink-session';
export const remember = (secret: string) => sessionStorage.setItem(SLOT, secret);
export const forget = () => sessionStorage.removeItem(SLOT);
export function recall(): string | null {
  const s = sessionStorage.getItem(SLOT);
  return s && /^[0-9a-f]{64}$/.test(s) ? s : null;
}
export const sessionKeys = (secret: string) => deriveKeys(hexToBytes(secret), 'session');

/** Reads the QR secret once and removes it from the address bar and history entry. */
export function takePairingSecret(): Uint8Array | null {
  const m = /^#pair=([0-9a-f]{64})$/.exec(location.hash);
  if (location.hash) history.replaceState(null, '', '/');
  return m ? hexToBytes(m[1]!) : null;
}

export { bytesToHex };
