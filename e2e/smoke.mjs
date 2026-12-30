// Smoke test of the built program itself: node e2e/smoke.mjs <PacketLink.exe>
// Never presses "Start sharing", so no LAN port opens. WebView2 debugging listens on loopback only, for this run only.
import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { createServer } from 'node:net';
import { cpus } from 'node:os';
import { chromium } from '@playwright/test';

const exe = process.argv[2];
const port = await new Promise((r) => { const s = createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
const ps = (c) => execFileSync('powershell', ['-NoProfile', '-Command', c], { encoding: 'utf8' }).trim();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const check = (name, ok, more = '') => { console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${more && `: ${more}`}`); if (!ok) process.exitCode = 1; };

const app = spawn(exe, [], { env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` }, stdio: 'ignore' });
let exited = false;
app.once('exit', () => { exited = true; });
let browser;
for (let i = 0; i < 40 && !browser; i++) { await sleep(500); browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`).catch(() => null); }
if (!browser) { check('window opens', false); app.kill(); process.exit(1); }
const page = browser.contexts()[0].pages()[0];
const seen = [];
page.on('request', (r) => seen.push(r.url()));
await page.reload();
await page.getByRole('heading', { level: 1 }).waitFor();
check('window opens with bundled page', page.url().startsWith('http://tauri.localhost'), page.url());
mkdirSync('test-results/shots', { recursive: true });
const body = await page.locator('main').innerText();
console.log(`INFO  usable network shown: ${await page.getByRole('radio', { name: /Ethernet|Wi-Fi/ }).count()}, refused list shown: ${/bị từ chối|Refused/.test(body)}`);
for (const n of ['Gửi', 'Đang truyền', 'Văn bản', 'Lịch sử', 'Cài đặt', 'Trang chủ']) await page.getByRole('navigation').getByRole('button', { name: n, exact: true }).click();
check('all pages open', true);
check('page loads nothing external', seen.length > 0 && seen.every((u) => /^(http:\/\/(tauri|ipc)\.localhost\/|data:)/.test(u)), `${seen.length} requests`);
const denied = await page.evaluate(async () => { try { await window.__TAURI_INTERNALS__.invoke('plugin:dialog|open', { options: {} }); return false; } catch { return true; } });
check('commands outside the capability are refused', denied);
// DevTools evaluation may itself bypass CSP for eval, so eval runs later from a timer, as page code would.
const csp = await page.evaluate(() => new Promise((done) => {
  const hits = new Set();
  addEventListener('securitypolicyviolation', (e) => hits.add(e.effectiveDirective));
  const s = document.createElement('script');
  s.textContent = 'window.inlineRan = 1';
  document.head.append(s);
  fetch('http://127.0.0.1:9/').catch(() => {});
  setTimeout(() => { try { new Function('window.evalRan = 1')(); } catch { /* expected */ } }, 50);
  setTimeout(() => done({ hits: [...hits], ran: Boolean(window.inlineRan || window.evalRan) }), 500);
}));
check('CSP blocks inline script, eval and outside fetch', !csp.ran && csp.hits.includes('connect-src') && csp.hits.some((h) => h.startsWith('script-src')), JSON.stringify(csp));

// A second start must hand over and end.
const second = spawn(exe, [], { stdio: 'ignore' });
const code = await Promise.race([new Promise((r) => second.once('exit', () => r('ended'))), sleep(8000).then(() => 'still running')]);
check('second start hands over', code === 'ended', code);
if (code !== 'ended') second.kill();

// Every process of this program, by walking the tree from its own id.
const tree = `$a=Get-CimInstance Win32_Process; $ids=@(${app.pid}); do { $n=$ids.Count; $ids+=@($a | ? { $ids -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId } | % ProcessId) } while ($ids.Count -gt $n);`;
const listeners = ps(`${tree} (Get-NetTCPConnection -State Listen | ? { $ids -contains $_.OwningProcess } | % { "$($_.LocalAddress):$($_.LocalPort)" }) -join ' '`);
check('no port except the test debugging port', listeners.split(' ').filter(Boolean).every((l) => l === `127.0.0.1:${port}`), listeners);
// Sampled for a while: names and ages show whether a match really belongs to this program (ids get reused).
const remote = () => ps(`${tree} (Get-NetTCPConnection | ? { $ids -contains $_.OwningProcess -and $_.RemoteAddress -notmatch '^(127\\.|0\\.0|::)' } | % { $q=$_; $x=$a | ? ProcessId -eq $q.OwningProcess; "$($q.RemoteAddress):$($q.RemotePort) $($x.Name) pid=$($x.ProcessId) parent=$($x.ParentProcessId) started=$($x.CreationDate.ToString('HH:mm:ss')) $($q.State)" }) -join [string][char]10`);
const out = new Set();
for (let i = 0; i < 6; i++) { remote().split('\n').map((l) => l.trim()).filter(Boolean).forEach((l) => out.add(l)); await sleep(1000); }
const own = [...out].filter((l) => l.includes(' PacketLink.exe '));
check('Packet Link itself opens no outside connection', own.length === 0, own.join(' | '));
console.log(`INFO  Microsoft's WebView2 runtime connected to: ${[...new Set([...out].map((l) => l.split(' ')[0]))].join(', ') || 'nothing'} (known limit, see SECURITY.md)`);
await sleep(8000);
const sample = () => JSON.parse(ps(`${tree} $p=Get-Process -Id $ids -ErrorAction SilentlyContinue; [pscustomobject]@{ rust=(Get-Process -Id ${app.pid}).PrivateMemorySize64/1MB; web=($p | ? Id -ne ${app.pid} | Measure-Object PrivateMemorySize64 -Sum).Sum/1MB; rustcpu=(Get-Process -Id ${app.pid}).CPU; webcpu=($p | ? Id -ne ${app.pid} | Measure-Object CPU -Sum).Sum } | ConvertTo-Json -Compress`));
const a = sample(), t = Date.now();
await sleep(15000);
const b = sample(), secs = (Date.now() - t) / 1000;
const pct = (x) => ((x / secs / cpus().length) * 100).toFixed(2);
console.log(`INFO  idle over ${secs.toFixed(0)} s: Rust ${b.rust.toFixed(0)} MB private, ${pct(b.rustcpu - a.rustcpu)}% CPU; WebView2 ${b.web.toFixed(0)} MB private, ${pct(b.webcpu - a.webcpu)}% CPU`);

await page.evaluate(() => void window.__TAURI_INTERNALS__.invoke('close_choice', { exit: true, remember: false })).catch(() => {});
for (let i = 0; i < 20 && !exited; i++) await sleep(300);
check('exits cleanly', exited);
if (!exited) app.kill();
process.exit();
