"""End-to-end test: inject into a throwaway Claude session and dictate twice.
Usage: python tests/e2e.py phrase.wav   (needs pywinpty, pyte)
The WAV must be 16 kHz 16-bit mono and say two words including "elephant":
three or more words would be submitted to Claude."""
import json, os, subprocess, sys, tempfile, threading, time, wave
import pyte
from winpty import PtyProcess
here = os.path.dirname(os.path.abspath(__file__)); root = os.path.dirname(here)
injector = os.path.join(root, "target", "release", "architect-inject.exe")
dbg = os.path.join(tempfile.mkdtemp(prefix="architect-e2e-"), "claude-debug.log")
w = wave.open(sys.argv[1]); assert (w.getframerate(), w.getnchannels(), w.getsampwidth()) == (16000, 1, 2)
pcm = b"\0" * 16000 + w.readframes(w.getnframes()) + b"\0" * 32000
env = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE")}
exe = os.path.expanduser(r"~\.local\bin\claude.exe")
p = PtyProcess.spawn([exe, "--settings", json.dumps({"voice": {"enabled": True, "mode": "tap"}}),
                      "--strict-mcp-config", "--debug-file", dbg],
                     cwd=os.environ.get("ARCHITECT_TEST_FOLDER", root), env=env, dimensions=(40, 120))
scr = pyte.Screen(120, 40); st = pyte.Stream(scr)
def rd():
    while True:
        try: st.feed(p.read(65536))
        except Exception: return
threading.Thread(target=rd, daemon=True).start()
def show(t): print(f"\n--- {t}"); print("\n".join(l.rstrip() for l in list(scr.display) if l.strip())[-1800:])
def wait(fn, s):
    e = time.time() + s
    while time.time() < e:
        if fn(): return True
        time.sleep(.1)
    return False
try:
    wait(lambda: any("❯" in l for l in scr.display), 15); time.sleep(1)
    r = subprocess.run([injector, str(p.pid)], capture_output=True, text=True); print("inject:", r.stdout.strip(), r.stderr.strip())
    if r.returncode: sys.exit("FAIL: injection")
    for take in (1, 2):                       # twice: restart must work too
        p.write(" "); pipe = None; end = time.time() + 3
        while pipe is None and time.time() < end:
            try: pipe = open(rf"\\.\pipe\architect-voice-{p.pid}", "wb", buffering=0)
            except OSError: time.sleep(.05)
        if pipe is None: p.write("\x1b"); show("no pipe"); sys.exit("FAIL: hook not active")
        t = time.time()
        for i in range(0, len(pcm), 3200):
            pipe.write(pcm[i:i + 3200]); time.sleep(max(0, t + (i + 3200) / 32000 - time.time()))
        pipe.close(); p.write(" ")
        busy = lambda: any("REC" in l or "Transcribing" in l for l in scr.display)
        wait(lambda: not busy(), 10); time.sleep(.3)
        hit = any("elephant" in l.lower() for l in scr.display); show(f"take {take} settled")
        print(f"take {take}: TRANSCRIPT IN PROMPT:", hit)
        if not hit: sys.exit("FAIL: no transcript")
        p.write("\x15"); time.sleep(.5)      # Ctrl+U: clear the prompt, nothing is submitted
    print("PASS")
    print("alive:", p.isalive())
finally:
    p.terminate(force=True); print("debug log:", dbg)
