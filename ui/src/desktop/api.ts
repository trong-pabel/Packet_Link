import { invoke } from '@tauri-apps/api/core';
import type { Mode, Transfer } from '../shared/types';

export interface View {
  share: null | {
    ip: string;
    prefix: number;
    port: number;
    origin: string;
    mode: Mode;
    adapter: string;
    kind: 'ethernet' | 'wifi';
    pairing: { step: 'none' } | { step: 'qr'; qr: string[]; left: number } | { step: 'pending' | 'approved'; code: string; device: string; ip: string; left: number };
    session: null | { device: string; ip: string; seconds: number; ends_in: number };
  };
  transfers: Transfer[];
  queue: { id: string; name: string; size: number; hidden: boolean; in_folder: boolean }[];
  notice: null | { code: string; n: number };
  quick_max: number;
}

export interface Settings {
  lang: 'vi' | 'en';
  theme: 'system' | 'light' | 'dark';
  port: number;
  receive_dir: string | null;
  bandwidth_mb: number;
  chunk_mib: number;
  quick_download_max_mib: number;
  history: boolean;
  debug: boolean;
  on_close: 'ask' | 'tray' | 'exit';
  cert_path: string | null;
  key_path: string | null;
}

export interface Info {
  settings: Settings;
  receive_dir: string | null;
  autostart: boolean;
  send_to: boolean;
  version: string;
}

export interface Adapters {
  ok: { id: string; name: string; kind: 'ethernet' | 'wifi'; ip: string; prefix: number }[];
  refused: { name: string; why: string }[];
}

export interface HistoryItem {
  at: number;
  dir: 'to_phone' | 'to_pc';
  names: string[];
  bytes: number;
  state: Transfer['state'];
}

export const call = <R = void>(cmd: string, args?: Record<string, unknown> | Uint8Array) => invoke<R>(cmd, args);
