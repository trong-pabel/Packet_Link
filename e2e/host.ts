import { type ChildProcess, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createInterface } from 'node:readline';
import { expect, type Page, test as base } from '@playwright/test';

const EXE = process.env.PACKETLINK_E2E_HOST ?? 'D:/BuildCache/PacketLink/target/release/examples/e2e_host.exe';

export class Host {
  port = 0;
  dir = '';
  private waiting: ((v: any) => void)[] = [];
  constructor(private p: ChildProcess) {
    createInterface({ input: p.stdout! }).on('line', (l) => this.waiting.shift()?.(JSON.parse(l)));
  }
  next = () => new Promise<any>((r) => this.waiting.push(r));
  async cmd(cmd: string, args: object = {}) {
    const r = this.next();
    this.p.stdin!.write(`${JSON.stringify({ cmd, ...args })}\n`);
    const v = await r;
    if (v?.error) throw new Error(`${cmd}: ${v.error}`);
    return v;
  }
  /** The newest transfer in the given direction. */
  async last(dir: 'to_pc' | 'to_phone') {
    return (await this.cmd('view')).transfers.find((t: any) => t.dir === dir);
  }
  async acceptNext(): Promise<string> {
    await expect.poll(async () => (await this.last('to_pc'))?.state).toBe('offered');
    const { id } = await this.last('to_pc');
    await this.cmd('accept', { id });
    return id;
  }
}

export const test = base.extend<{ host: Host; requests: string[] }>({
  host: async ({}, use) => {
    const p = spawn(EXE, { stdio: ['pipe', 'pipe', 'inherit'] });
    const h = new Host(p);
    const { port, dir } = await h.next();
    Object.assign(h, { port, dir });
    await use(h);
    p.stdin.end();
    await new Promise((r) => p.once('exit', r));
  },
  requests: async ({ page }, use) => {
    const seen: string[] = [];
    page.on('request', (r) => seen.push(r.url()));
    page.on('websocket', (w) => seen.push(w.url()));
    await use(seen);
  },
});

export async function pair(page: Page, host: Host) {
  await page.goto(await host.cmd('url'));
  const code = (await page.getByTestId('code').textContent())!;
  expect((await host.cmd('view')).share.pairing.code).toBe(code);
  await host.cmd('approve', { id: code });
  await expect(page.getByText('Đã kết nối với PC')).toBeVisible();
}

export const sha = (b: Buffer) => createHash('sha256').update(b).digest('hex');
export { expect };
