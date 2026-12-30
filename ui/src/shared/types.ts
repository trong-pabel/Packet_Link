export type State = 'preparing' | 'offered' | 'active' | 'verifying' | 'done' | 'rejected' | 'cancelled' | 'failed' | 'expired';
export type Mode = 'quick' | 'https';

export interface FileView {
  id: string;
  name: string;
  size: number;
  done: number;
  state: State;
  error: string | null;
  danger: boolean;
  sha256: string | null;
  verified: boolean;
}

export interface Transfer {
  id: string;
  dir: 'to_phone' | 'to_pc';
  kind: 'files' | 'text';
  state: State;
  error: string | null;
  paused: boolean;
  speed: number;
  created: number;
  size: number;
  files: FileView[];
  zip: FileView | null;
  chunk: number;
  text?: string | null;
}

export const isFinal = (s: State) => !['preparing', 'offered', 'active', 'verifying'].includes(s);
