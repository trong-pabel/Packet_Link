import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, type Page, test } from '@playwright/test';

// The desktop page with a fake Tauri bridge. The real bridge is covered by the smoke test of the built program.
test.skip(({ browserName }) => browserName !== 'chromium', 'WebView2 is Chromium');

const session = { device: 'iPhone', ip: '192.168.1.20', seconds: 61, ends_in: 7000 };
const share = { ip: '192.168.1.10', prefix: 24, port: 8686, origin: 'http://192.168.1.10:8686', mode: 'quick', adapter: 'Wi-Fi', kind: 'wifi', pairing: { step: 'none' }, session: null as unknown };
const offer = {
  id: 'o1', dir: 'to_pc', kind: 'files', state: 'offered', size: 10, done: 0, speed: 0, paused: false, chunk: 4194304, error: null, zip: null, text: null,
  files: [{ id: 'f1', name: '<img src=x onerror=alert(1)>.exe', size: 10, done: 0, state: 'offered', danger: true, verified: false, sha256: null, error: null }],
};
const base = { share: null as unknown, transfers: [] as unknown[], queue: [] as unknown[], notice: null, quick_max: 536870912 };

async function open(page: Page, view: object, settings: object = {}) {
  await page.setViewportSize({ width: 1060, height: 740 });
  const root = join(import.meta.dirname, '../ui/dist/desktop');
  await page.route('http://tauri.localhost/**', (r) => {
    const p = new URL(r.request().url()).pathname;
    const type = p.endsWith('.js') ? 'text/javascript' : p.endsWith('.css') ? 'text/css' : p.endsWith('.svg') ? 'image/svg+xml' : 'text/html';
    return r.fulfill({ body: readFileSync(join(root, p === '/' ? 'index.html' : p)), contentType: type });
  });
  await page.addInitScript(([v, s]) => {
    const w = window as any;
    w.calls = [];
    w.__TAURI_INTERNALS__ = {
      transformCallback: () => 0,
      invoke: async (cmd: string, args: any) => {
        w.calls.push([cmd, args]);
        if (cmd === 'view') return v;
        if (cmd === 'history') return [];
        if (cmd === 'adapters') return { ok: [{ id: '1-c0a8010a', name: 'Wi-Fi', kind: 'wifi', ip: '192.168.1.10', prefix: 24 }], refused: [{ name: 'vEthernet', why: 'adapter_virtual' }] };
        if (cmd === 'start' && args.port === 8686) throw 'port_busy';
        if (cmd === 'suggest') return 8687;
        if (cmd === 'info') return { receive_dir: 'D:\\Nhận', autostart: false, send_to: false, version: '0.1.0', settings: { lang: 'vi', theme: 'light', port: 8686, receive_dir: null, bandwidth_mb: 0, chunk_mib: 4, quick_download_max_mib: 512, history: false, debug: false, on_close: 'ask', cert_path: null, key_path: null, ...s } };
        return undefined;
      },
    };
  }, [view, settings] as const);
  await page.goto('http://tauri.localhost/');
}
const calls = (page: Page) => page.evaluate(() => (window as any).calls as [string, any][]);
const shot = (page: Page, n: string) => page.screenshot({ path: `test-results/shots/desktop-${n}.png` });

test('start screen: LAN adapter, refused adapters, busy port', async ({ page }) => {
  await open(page, base);
  await expect(page.getByRole('radio', { name: /Wi-Fi/ })).toBeChecked();
  await page.getByText('Bộ điều hợp bị từ chối').click();
  await expect(page.getByText('vEthernet: bộ điều hợp ảo hoặc VPN')).toBeVisible();
  await shot(page, 'start');
  await page.getByRole('button', { name: 'Bắt đầu chia sẻ' }).click();
  await page.getByRole('button', { name: 'Dùng cổng 8687' }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c[0] === 'start').map((c) => c[1].port)).toEqual([8686, 8687]);
  await page.getByRole('radio', { name: /HTTPS/ }).click();
  await expect(page.getByRole('button', { name: 'Bắt đầu chia sẻ' })).toBeDisabled();
});

test('QR, countdown and approval', async ({ page }) => {
  const qr = Array.from({ length: 45 }, (_, y) => Array.from({ length: 45 }, (_, x) => ((x * y + x) % 3 ? '0' : '1')).join(''));
  await open(page, { ...base, share: { ...share, pairing: { step: 'qr', qr, left: 90 } } });
  await expect(page.getByRole('img', { name: 'Quét bằng Camera của iPhone' })).toBeVisible();
  await expect(page.getByRole('timer')).toContainText('1:2');
  await shot(page, 'qr');
});

test('pairing request shows the code', async ({ page }) => {
  await open(page, { ...base, share: { ...share, pairing: { step: 'pending', code: '012345', device: 'iPhone', ip: '192.168.1.20', left: 50 } } });
  await expect(page.getByText('012345')).toBeVisible();
  await page.getByRole('button', { name: 'Cho phép', exact: true }).click();
  expect((await calls(page)).at(-1)).toEqual(['answer', { request: '012345', allow: true }]);
});

test('dangerous file needs its own confirmation and names stay text', async ({ page }) => {
  await open(page, { ...base, share: { ...share, session }, transfers: [offer], queue: [{ id: 'q', name: 'báo cáo.pdf', size: 6e8, hidden: true, in_folder: false }] }, { theme: 'dark' });
  const accept = page.getByTestId('offer').getByRole('button', { name: 'Nhận', exact: true });
  await expect(accept).toBeDisabled();
  expect(await page.locator('img').count()).toBe(0);
  await expect(page.getByText(/Có tệp vượt/)).toBeVisible();
  await page.getByLabel('Tôi hiểu và vẫn muốn nhận').check();
  await shot(page, 'connected');
  await accept.click();
  expect((await calls(page)).at(-1)).toEqual(['accept', { id: 'o1', confirmed: true, choose: false }]);
});

test('every page renders in both languages without overflow', async ({ page }) => {
  for (const [lang, names] of [['vi', ['Gửi', 'Đang truyền', 'Văn bản', 'Lịch sử', 'Cài đặt']], ['en', ['Send', 'Transfers', 'Text', 'History', 'Settings']]] as const) {
    await page.unrouteAll();
    await open(page, { ...base, share: { ...share, session } }, { lang });
    for (const n of names) {
      await page.getByRole('navigation').getByRole('button', { name: n, exact: true }).click();
      await expect(page.getByRole('heading', { name: n, level: 1 })).toBeVisible();
      expect(await page.evaluate(() => [...document.querySelectorAll('main, body')].every((e) => e.scrollWidth <= e.clientWidth))).toBe(true);
    }
    await shot(page, `settings-${lang}`);
  }
});
