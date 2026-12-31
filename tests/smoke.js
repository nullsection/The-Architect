// Tests the hook inside Node. Usage: node tests/smoke.js <audio-capture.node> <voice-call.node>
// Never records from a microphone: it stops if the real module was loaded.
const { spawnSync, execFileSync } = require('child_process'), net = require('net'), path = require('path'), assert = require('assert');
const [real, other, mode] = process.argv.slice(2).map((p, i) => i < 2 ? path.resolve(p) : p);
const inject = () => spawnSync(path.join(__dirname, '../target/release/architect-inject.exe'), [String(process.pid)], { encoding: 'utf8' });
const loaded = f => process.report.getReport().sharedObjects.some(s => s.toLowerCase().endsWith(f.toLowerCase()));
const sleep = ms => new Promise(r => setTimeout(r, ms));
const send = b => new Promise((res, rej) => { const c = net.connect('\\\\.\\pipe\\architect-voice-' + process.pid); c.on('error', rej); c.on('close', res); c.end(b); });
const ok = m => console.log('ok  ', m);
(async () => {
  if (mode) {                                  // child: the real module is loaded first
    const a = require(real), before = a.startRecording, play = a.startPlayback, got = [], src = Buffer.alloc(64000).map((_, i) => i * 3);
    assert(loaded(real)); const r = inject(); assert.equal(r.stdout.trim(), 'Injected', r.stderr);
    if (mode === 'late-status') { assert.equal(a.microphoneAuthorizationStatus(), 3); a.stopRecording(); assert(!a.isRecording()); }
    assert.equal(a.startRecording(b => got.push(b), () => {}), true); assert(a.startRecording !== before); assert(a.startPlayback === play);
    await sleep(100); await send(src); await sleep(200); a.stopRecording();
    assert(Buffer.concat(got).equals(src), 'audio is not ours'); assert(!a.isRecording());
    for (let i = 0; i < 50; i++) { assert(before.call(a, () => {}, () => {})); a.stopRecording(); }   // the old function, still held by someone
    global.gc?.(); await sleep(100); return ok(mode + ': takes over a loaded module');
  }
  let r = inject(); assert.equal(r.stdout.trim(), 'Injected', r.stderr); ok('injected');
  assert.equal(inject().stdout.trim(), 'AlreadyInjected'); ok('second injection is a no-op');
  require(other); assert(loaded(other)); ok('other addons load normally');
  const a = require(real); assert(!loaded(real), 'REAL MODULE LOADED'); ok('audio-capture redirected');
  assert.equal(Object.keys(a).length, 8); assert.equal(a.microphoneAuthorizationStatus(), 3);
  let got = []; const src = Buffer.alloc(100002).map((_, i) => i * 7);
  assert.equal(a.startRecording(b => got.push(b), () => {}), true); assert(a.isRecording());
  await sleep(100); await send(src); await sleep(200);
  assert(Buffer.concat(got).equals(src)); ok('bytes in = bytes out');
  got = []; await send(src); await sleep(200); assert(Buffer.concat(got).equals(src)); ok('producer can reconnect');
  a.stopRecording(); assert(!a.isRecording());
  for (let i = 0; i < 200; i++) { a.startRecording(b => got.push(b), () => {}); if (i % 2) a.stopRecording(); }
  got = []; a.startRecording(b => got.push(b), () => {}); await sleep(200); await send(src); await sleep(200);
  assert(Buffer.concat(got).equals(src)); ok('still works after 200 rapid restarts');
  a.stopRecording(); await sleep(100); await assert.rejects(send(src)); ok('pipe is gone after stop');
  for (const m of ['late-status', 'late-start']) process.stdout.write(execFileSync(process.execPath, ['--expose-gc', __filename, real, other, m], { encoding: 'utf8' }));
  console.log('PASS');
})().catch(e => { console.error('FAIL', e); process.exit(1); });
