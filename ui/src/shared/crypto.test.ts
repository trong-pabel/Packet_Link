import { expect, test } from 'vitest';
import { bytesToHex, deriveKeys, hexToBytes, open, replyAad, seal, utf8ToBytes } from './crypto';

test('derives the same keys as the Rust side', () => {
  const k = deriveKeys(new Uint8Array(32).fill(7), 'session');
  expect(bytesToHex(k.toPc)).toBe('075acb9470c07723d3b09fb9ac1fe4ef9686cd9aaf1c2deb3980eb759e7a8320');
  expect(bytesToHex(k.toPhone)).toBe('e9b05cd8b5b877d115fde89ba857398f41bd108bd43de8d54e90b9df66993237');
});

test('XChaCha20-Poly1305 standard vector (draft-irtf-cfrg-xchacha-03 A.3.1)', () => {
  const key = Uint8Array.from({ length: 32 }, (_, i) => 0x80 + i);
  const nonce = Uint8Array.from({ length: 24 }, (_, i) => 0x40 + i);
  const ct = 'bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b4522f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff921f9664c97637da9768812f615c68b13b52ec0875924c1c7987947deafd8780acf49';
  const sealed = new Uint8Array([...nonce, ...hexToBytes(ct)]);
  const pt = open(key, hexToBytes('50515253c0c1c2c3c4c5c6c7'), sealed);
  expect(new TextDecoder().decode(pt)).toMatch(/^Ladies and Gentlemen of the class of '99/);
});

test('refuses altered data, a wrong context and a wrong order', () => {
  const k = deriveKeys(new Uint8Array(32), 'pair');
  const { body, nonce } = seal(k.toPc, replyAad('/x', new Uint8Array(24), 1), utf8ToBytes('hi'));
  expect(nonce.length).toBe(24);
  expect(open(k.toPc, replyAad('/x', new Uint8Array(24), 1), body)).toEqual(utf8ToBytes('hi'));
  expect(() => open(k.toPc, replyAad('/x', new Uint8Array(24), 2), body)).toThrow();
  expect(() => open(k.toPhone, replyAad('/x', new Uint8Array(24), 1), body)).toThrow();
  body[30]! ^= 1;
  expect(() => open(k.toPc, replyAad('/x', new Uint8Array(24), 1), body)).toThrow();
});
