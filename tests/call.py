"""One voice call with Claude's own call module and our hook, without Claude or an account.

Usage: python tests/call.py <voice-call.node> [before|during]
Node runs the module as Claude's helper does. A browser without a window is the far end: it speaks at
660 Hz and says which pitch it hears. We speak at 440 Hz through the hook's pipe. `before` and `during`
say when the hook comes: before the devices are open, or while the call runs. Until then the module
records the microphone, and the sound goes to that browser only.
Needs Node, Edge or Chrome, a microphone and a speaker. Nothing is played.
"""
import array, ctypes, http.server, json, math, os, shutil, socket, subprocess, sys, tempfile, threading, time
from ctypes import wintypes as W
from pathlib import Path

RELEASE = Path(__file__).resolve().parents[1] / "target/release"
RATE, OURS, THEIRS, SECONDS = 48000, 440, 660, 6
SERVE = "require(process.argv[1]).voiceCallServe().then(() => process.exit(0), e => { console.error(e); process.exit(1) })"
PAGE = """<!doctype html><script>
const say = x => fetch('/log', {method: 'POST', body: JSON.stringify(x)}).then(r => r.text());
(async () => { try {
  const pc = new RTCPeerConnection(), ac = new AudioContext({sampleRate: 48000}); await ac.resume();
  const out = ac.createMediaStreamDestination(), loud = ac.createGain(), wave = ac.createGain();
  loud.gain.value = 0; loud.connect(out);
  // Changes its loudness as speech does, or it is taken for noise and removed.
  for (const [hz, v] of [[660, 1], [1320, .4]]) {
    const o = ac.createOscillator(), g = ac.createGain(); o.frequency.value = hz; g.gain.value = v; o.connect(g).connect(wave); o.start();
  }
  const slow = ac.createOscillator(), depth = ac.createGain(); slow.frequency.value = 4; depth.gain.value = .4;
  slow.connect(depth).connect(wave.gain); slow.start(); wave.connect(loud);
  pc.ontrack = e => {
    const s = new MediaStream([e.track]), a = new Audio(); a.srcObject = s; a.muted = true; a.play();
    const an = ac.createAnalyser(); an.fftSize = 8192; ac.createMediaStreamSource(s).connect(an);
    const b = new Float32Array(an.frequencyBinCount);
    setInterval(async () => {
      an.getFloatFrequencyData(b); let m = 10; for (let i = 10; i < b.length; i++) if (b[i] > b[m]) m = i;
      if (await say({hears: m * 48000 / 8192, db: b[m]}) == 'speak') loud.gain.value = .3;
    }, 250);
  };
  await pc.setRemoteDescription({type: 'offer', sdp: await (await fetch('/offer')).text()});
  pc.addTrack(out.stream.getAudioTracks()[0], out.stream); await pc.setLocalDescription(await pc.createAnswer());
  await new Promise(r => { pc.onicegatheringstatechange = () => pc.iceGatheringState == 'complete' && r(); setTimeout(r, 2000); });
  await fetch('/answer', {method: 'POST', body: pc.localDescription.sdp});
} catch (e) { say({error: String(e)}); } })()
</script>"""


def browser():
    for place in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"):
        for name in (r"Microsoft\Edge\Application\msedge.exe", r"Google\Chrome\Application\chrome.exe"):
            if (path := Path(os.environ.get(place, "")) / name).is_file():
                return path
    sys.exit("FAIL  Neither Edge nor Chrome is installed, so there is no far end")


class Overlapped(ctypes.Structure):
    _fields_ = [("a", ctypes.c_void_p), ("b", ctypes.c_void_p), ("offset", ctypes.c_uint64), ("event", W.HANDLE)]


class Pipe:
    """Reads and writes at the same time, which Python's own files cannot."""

    def __init__(self, name):
        self.k = ctypes.WinDLL("kernel32", use_last_error=True)
        self.k.CreateFileW.restype = self.k.CreateEventW.restype = W.HANDLE
        end = time.time() + 5
        while (h := self.k.CreateFileW(name, 0xC0000000, 0, None, 3, 0x40000000, None)) in (None, W.HANDLE(-1).value):
            if time.time() > end:
                raise OSError(f"no {name} (error {ctypes.get_last_error()}): the hook did not find WASAPI's functions")
            time.sleep(0.02)
        self.h = W.HANDLE(h)

    def _run(self, call, buffer, size):
        o, done = Overlapped(event=self.k.CreateEventW(None, True, False, None)), W.DWORD()
        if call(self.h, buffer, size, None, ctypes.byref(o)) or ctypes.get_last_error() == 997:  # still at it
            ok = self.k.GetOverlappedResult(self.h, ctypes.byref(o), ctypes.byref(done), True)
        else:
            ok = False
        self.k.CloseHandle(W.HANDLE(o.event))
        return done.value if ok else 0

    def read(self):
        buffer = ctypes.create_string_buffer(3840)
        size = self._run(self.k.ReadFile, buffer, 3840)
        return buffer.raw[:size]

    def write(self, pcm):
        return self._run(self.k.WriteFile, pcm, len(pcm)) == len(pcm)


def voice(first, count):
    def at(i):
        t = math.tau * i / RATE
        return int(9000 * (1 + 0.4 * math.sin(4 * t)) * (math.sin(OURS * t) + 0.4 * math.sin(2 * OURS * t)))
    return array.array("h", map(at, range(first, first + count))).tobytes()


def strength(samples, hz):
    """The part of the loudness that is at this pitch, 0 to 1."""
    c = sum(s * math.cos(math.tau * hz * i / RATE) for i, s in enumerate(samples))
    d = sum(s * math.sin(math.tau * hz * i / RATE) for i, s in enumerate(samples))
    return 2 * (c * c + d * d) / (len(samples) * (sum(s * s for s in samples) or 1))


def call(module, when, folder):
    helper = subprocess.Popen(["node", "-e", SERVE, str(Path(module).resolve())], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding="utf-8")
    offered, over, state, heard, got = threading.Event(), threading.Event(), {"events": []}, [], bytearray()
    connected, hooked = threading.Event(), threading.Event()

    def tell(**command):
        helper.stdin.write(json.dumps(command) + "\n")
        helper.stdin.flush()

    def events():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.connect(("192.0.2.1", 9))  # sends nothing: only finds this PC's own address
            address = s.getsockname()[0]
        for line in helper.stdout:
            event = json.loads(line)
            state["events"].append(event["event"])
            if event["event"] == "offer":
                state["offer"] = event["sdp"].replace("0.0.0.0", address)
                offered.set()
            if event["event"] == "connected":
                connected.set()

    class FarEnd(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def reply(self, text, kind="text/plain"):
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(text.encode())))
            self.end_headers()
            self.wfile.write(text.encode())

        def do_GET(self):
            if self.path == "/offer":
                offered.wait(10)
            self.reply({"/": PAGE, "/offer": state.get("offer", "")}.get(self.path, ""), "text/html")

        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"])).decode()
            if self.path == "/answer":
                tell(op="answer", sdp=body)
            elif "hears" in (news := json.loads(body)):
                heard.append((time.time(), news["hears"]))
            else:
                state["problem"] = news["error"]
            self.reply("speak" if hooked.is_set() else "wait")

    def hook():
        r = subprocess.run([RELEASE / "architect-inject.exe", str(helper.pid), RELEASE / "architect_call_hook.dll"],
                           capture_output=True, text=True)
        assert r.returncode == 0, f"the hook could not be loaded: {r.stdout}{r.stderr}"
        pipe = Pipe(rf"\\.\pipe\architect-call-{helper.pid}")
        hooked.set()
        return pipe

    def listen(pipe):
        while not over.is_set() and (pcm := pipe.read()):
            got.extend(pcm)

    def speak(pipe):
        sent, start = 0, time.perf_counter()
        while not over.is_set() and pipe.write(voice(sent, 960)):
            sent += 960
            time.sleep(max(0, start + sent / RATE - time.perf_counter()))

    def alive():  # without regular lines the module thinks that Claude is gone
        while not over.wait(1):
            tell(op="alive")

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FarEnd)
    far = None
    try:
        for job in (events, server.serve_forever):
            threading.Thread(target=job, daemon=True).start()
        time.sleep(0.5)
        pipe = hook() if when == "before" else None
        tell(op="open")
        assert offered.wait(10), f"the module made no offer after \"open\", only {state['events']}"
        threading.Thread(target=alive, daemon=True).start()
        far = subprocess.Popen([browser(), "--headless=new", "--autoplay-policy=no-user-gesture-required", "--mute-audio",
                                "--disable-features=WebRtcHideLocalIpsWithMdns", "--allow-loopback-in-peer-connection",
                                "--no-first-run", f"--user-data-dir={folder}", f"http://127.0.0.1:{server.server_port}/"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        assert connected.wait(20), f"the call did not connect: {state['events']} {state.get('problem', '')}"
        if when == "during":
            time.sleep(1)
            pipe = hook()
        for job in (listen, speak):
            threading.Thread(target=job, args=(pipe,), daemon=True).start()
        time.sleep(2)  # until both sides have settled
        before, start = len(got), time.time()
        time.sleep(SECONDS)
        seconds, arrived = time.time() - start, (len(got) - before) / 2 / RATE
        pitches = [hz for at, hz in heard if at > start + 1]
        right = sum(abs(hz - OURS) < 15 for hz in pitches)
        assert pitches and right >= 0.8 * len(pitches), f"the far end did not hear {OURS} Hz from us, but {pitches}"
        assert arrived > 0.95 * seconds, f"only {arrived:.1f} s of sound came back in {seconds:.1f} s"
        reply = array.array("h", bytes(got[-RATE * 2:]))
        part = strength(reply, THEIRS)
        assert max(reply) > 500 and part > 0.4, f"what came back is not {THEIRS} Hz: {part:.0%} of it, peak {max(reply)}"
        over.set()
        tell(op="close")
        helper.wait(5)
        return f"both directions carry sound, {arrived:.1f} s in {seconds:.1f} s"
    finally:
        over.set()
        helper.kill()
        if far:
            subprocess.run(["taskkill", "/PID", str(far.pid), "/T", "/F"], capture_output=True)
        server.shutdown()


if __name__ == "__main__":
    when = sys.argv[2] if len(sys.argv) > 2 else "before"
    folder = tempfile.mkdtemp(prefix="architect-call-")
    try:
        print(f"ok    hook {when} the call: {call(sys.argv[1], when, folder)}")
    except (AssertionError, OSError, subprocess.TimeoutExpired) as e:
        sys.exit(f"FAIL  hook {when} the call: {e}")
    finally:
        time.sleep(0.5)  # the browser lets go of its files
        shutil.rmtree(folder, ignore_errors=True)
