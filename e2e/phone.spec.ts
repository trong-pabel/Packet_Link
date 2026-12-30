import { randomBytes } from 'node:crypto';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, pair, sha, test } from './host';

const MB = 1024 * 1024;
let dir: string;
test.beforeAll(() => { dir = mkdtempSync(join(tmpdir(), 'packetlink-e2e-')); });
test.afterAll(() => rmSync(dir, { recursive: true, force: true }));
const make = (name: string, data: Buffer) => {
  const p = join(dir, name);
  writeFileSync(p, data);
  return p;
};

test('one QR, many transfers both ways, then revoked', async ({ page, host, requests }) => {
  await pair(page, host);
  expect(page.url()).toBe(`http://127.0.0.1:${host.port}/`); // the secret left the address bar
  await expect(page.getByText('Đã mã hóa nội dung. Chỉ sử dụng trên mạng riêng tin cậy. Giao diện HTTP chưa được xác thực.')).toBeVisible();

  // Phone to PC, twice, without pairing again.
  for (const round of [1, 2]) {
    const files = [make(`ảnh ${round}.jpg`, randomBytes(5 * MB)), make(`rỗng ${round}.txt`, Buffer.alloc(0)), make(`a ${round}.bin`, randomBytes(99))];
    await page.getByTestId('files').setInputFiles(files);
    await page.getByTestId('review').getByRole('button', { name: /^Gửi/ }).click();
    await host.acceptNext();
    await expect.poll(async () => (await host.last('to_pc')).state, { timeout: 20_000 }).toBe('done');
    const got = (await host.last('to_pc')).files;
    files.forEach((f, i) => expect(got[i].sha256).toBe(sha(readFileSync(f))));
  }

  // PC to phone.
  const big = randomBytes(9 * MB + 7);
  await host.cmd('send', { paths: [make('phim.mp4', big), make('ghi chú.txt', Buffer.from('xin chào'))], zip: false });
  const card = page.getByTestId('card-files-to_phone').first();
  await card.getByRole('button', { name: 'Nhận' }).click();
  await card.getByRole('button', { name: 'Tải tất cả (ZIP)' }).click();
  await card.getByRole('button', { name: 'Tải', exact: true }).first().click();
  const [d] = await Promise.all([page.waitForEvent('download'), card.getByRole('link', { name: 'Lưu vào iPhone' }).first().click()]);
  expect(d.suggestedFilename()).toBe('phim.mp4');
  expect(sha(readFileSync(await d.path()))).toBe(sha(big));
  await card.getByRole('listitem').last().getByRole('button', { name: 'Tải', exact: true }).click();
  await expect(card.getByRole('link', { name: 'Lưu vào iPhone' })).toHaveCount(2);

  // Text both ways; markup stays text.
  const evil = '<img src=x onerror=alert(1)> \u202e 日本語';
  await host.cmd('text', { text: evil });
  await page.getByTestId('card-text-to_phone').getByRole('button', { name: 'Nhận' }).click();
  await expect(page.locator('pre')).toHaveText(evil);
  expect(await page.locator('img').count()).toBe(0);
  await page.getByRole('button', { name: 'Văn bản' }).click();
  await page.getByRole('textbox').fill('từ iPhone <b>');
  await page.getByRole('button', { name: 'Gửi', exact: true }).click();
  await host.acceptNext();
  await expect.poll(async () => (await host.last('to_pc')).text).toBe('từ iPhone <b>');

  expect(requests.length).toBeGreaterThan(5);
  for (const u of requests) expect(u).toMatch(new RegExp(`^(http|ws|blob:http)://127\\.0\\.0\\.1:${host.port}/`));
  for (const u of requests) expect(u).not.toMatch(/[0-9a-f]{64}/);

  await host.cmd('disconnect');
  await expect(page.getByText('Phiên đã kết thúc')).toBeVisible();
  expect(await page.evaluate(() => sessionStorage.getItem('packetlink-session'))).toBeNull();
  await page.reload();
  await expect(page.getByText('Quét mã QR trên PC')).toBeVisible();
});

test('continues an upload after the page reloads', async ({ page, host }) => {
  await pair(page, host);
  const data = randomBytes(120 * MB);
  const file = make('lớn.mov', data);
  await page.getByTestId('photos').setInputFiles(file);
  await page.getByTestId('review').getByRole('button', { name: /^Gửi/ }).click();
  await host.acceptNext();
  await expect.poll(async () => (await host.last('to_pc')).files[0].done, { intervals: [50] }).toBeGreaterThan(8 * MB);
  await page.evaluate(() => { onbeforeunload = null; });
  page.on('dialog', (d) => d.accept());
  await page.reload();
  await expect(page.getByText('Trang đã tải lại. Chọn lại đúng tệp này để gửi tiếp.')).toBeVisible();
  const kept = (await host.last('to_pc')).files[0].done;
  expect(kept).toBeGreaterThan(8 * MB);
  await page.getByTestId('reselect').setInputFiles(make('khác.mov', Buffer.from('x')));
  await expect(page.getByText('Tệp không khớp tên hoặc kích thước.')).toBeVisible();
  await page.getByTestId('reselect').setInputFiles(file);
  await expect.poll(async () => (await host.last('to_pc')).state, { timeout: 40_000 }).toBe('done');
  expect((await host.last('to_pc')).files[0].sha256).toBe(sha(data));
  expect((await host.last('to_pc')).files[0].done).toBe(data.length);
});

test('theme button: saved, follows the phone, and leaves a running upload alone', async ({ page, host }) => {
  const root = page.locator('html');
  const light = page.getByRole('button', { name: 'Chuyển sang giao diện sáng' });
  const dark = page.getByRole('button', { name: 'Chuyển sang giao diện tối' });
  await page.emulateMedia({ colorScheme: 'light' });
  await pair(page, host);
  await expect(root).toHaveAttribute('data-theme', 'light');
  await dark.click();
  await expect(root).toHaveAttribute('data-theme', 'dark');
  await page.reload();
  await expect(page.getByText('Đã kết nối với PC')).toBeVisible();
  await expect(root).toHaveAttribute('data-theme', 'dark');

  await light.click(); // same as the phone again, so it follows the phone
  await page.emulateMedia({ colorScheme: 'dark' });
  await expect(root).toHaveAttribute('data-theme', 'dark');

  const data = randomBytes(100 * MB);
  await page.getByTestId('files').setInputFiles(make('đổi màu.bin', data));
  await page.getByTestId('review').getByRole('button', { name: /^Gửi/ }).click();
  await host.acceptNext();
  await expect.poll(async () => (await host.last('to_pc')).files[0].done, { intervals: [50] }).toBeGreaterThan(0);
  await light.click();
  await expect(root).toHaveAttribute('data-theme', 'light');
  expect((await host.last('to_pc')).state).toBe('active');
  await dark.click();
  await expect.poll(async () => (await host.last('to_pc')).state, { timeout: 40_000 }).toBe('done');
  expect((await host.last('to_pc')).files[0].sha256).toBe(sha(data));
});

test('declining, cancelling and a refused pairing', async ({ page, host, context }) => {
  await pair(page, host);
  await host.cmd('send', { paths: [make('không cần.txt', Buffer.from('1'))], zip: false });
  await page.getByRole('button', { name: 'Từ chối' }).click();
  await expect.poll(async () => (await host.last('to_phone')).state).toBe('rejected');
  await page.getByTestId('files').setInputFiles(make('hủy.bin', randomBytes(100 * MB)));
  await page.getByTestId('review').getByRole('button', { name: /^Gửi/ }).click();
  await host.acceptNext();
  await page.getByRole('button', { name: 'Hủy', exact: true }).click();
  await expect.poll(async () => (await host.last('to_pc')).state).toBe('cancelled');
  await expect.poll(() => readdirSync(host.dir, { recursive: true }).filter((f) => String(f).endsWith('.part')).length).toBe(0);
  const second = await context.newPage();
  await second.goto(`http://127.0.0.1:${host.port}/#pair=${'0'.repeat(64)}`);
  await expect(second.getByText('Không ghép nối được')).toBeVisible();
});

for (const [w, h] of [[390, 844], [375, 667], [393, 852], [430, 932], [844, 390]] as const) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test(`fits ${w}x${h} ${colorScheme}`, async ({ page, host }, info) => {
      await page.setViewportSize({ width: w, height: h });
      await page.emulateMedia({ colorScheme });
      await pair(page, host);
      await host.cmd('send', { paths: [make(`${'rất-dài-'.repeat(12)}.pdf`, Buffer.from('x')), make('b.txt', Buffer.from('y'))], zip: false });
      await page.getByRole('button', { name: 'Nhận' }).click();
      await expect(page.getByRole('button', { name: 'Tải', exact: true })).toHaveCount(2);
      for (const lang of ['vi', 'en']) {
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
        for (const b of await page.getByRole('button').all()) expect((await b.boundingBox())!.height).toBeGreaterThanOrEqual(44);
        await page.screenshot({ path: `test-results/shots/${info.project.name}-${w}-${colorScheme}-${lang}.png` });
        if (lang === 'vi') await page.getByRole('button', { name: 'English' }).click();
      }
    });
  }
}
