import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';
import { hkdf } from '@noble/hashes/hkdf.js';
import { sha256 } from '@noble/hashes/sha2.js';
import { bytesToHex, concatBytes, hexToBytes, utf8ToBytes } from '@noble/hashes/utils.js';

export { bytesToHex, hexToBytes, sha256, utf8ToBytes };

export interface Keys {
  toPc: Uint8Array;
  toPhone: Uint8Array;
}

/** Same derivation as `crypto.rs`. */
export function deriveKeys(secret: Uint8Array, purpose: 'pair' | 'session'): Keys {
  const one = (dir: string) => hkdf(sha256, secret, undefined, utf8ToBytes(`packetlink/1/${purpose}/${dir}`), 32);
  return { toPc: one('to-pc'), toPhone: one('to-phone') };
}

export function seal(key: Uint8Array, aad: Uint8Array, msg: Uint8Array) {
  const nonce = crypto.getRandomValues(new Uint8Array(24));
  return { nonce, body: concatBytes(nonce, xchacha20poly1305(key, nonce, aad).encrypt(msg)) };
}

/** Throws when anything was altered. */
export function open(key: Uint8Array, aad: Uint8Array, sealed: Uint8Array): Uint8Array {
  return xchacha20poly1305(key, sealed.subarray(0, 24), aad).decrypt(sealed.subarray(24));
}

/** Binds an answer to the request it belongs to. */
export function replyAad(path: string, nonce: Uint8Array, seq?: number): Uint8Array {
  const parts = [utf8ToBytes(`re ${path} `), nonce];
  if (seq !== undefined) {
    const n = new Uint8Array(8);
    new DataView(n.buffer).setBigUint64(0, BigInt(seq));
    parts.push(n);
  }
  return concatBytes(...parts);
}
