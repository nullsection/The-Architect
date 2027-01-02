"""Does voice still work after an update of Claude Code? Run this first, then look at what fails.

Usage: python tests/claude_update.py [--live] [--claude <claude.exe>]
Takes the sound modules out of the installed claude.exe and runs them with our hooks, outside of Claude:
no account, no allowance, nothing played. One check records the microphone for a few seconds, for a
browser on this PC only. --live adds a real dictation prompt and a real call, which use the allowance.
Needs a build, Node, and Edge or Chrome. --live also needs a folder that Claude trusts, this one or
ARCHITECT_TEST_FOLDER.
"""
import argparse, concurrent.futures, mmap, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RELEASE = ROOT / "target/release"
TESTED = re.search(r"Claude Code ([\d.]+\d)", (ROOT / "docs/voice-calls.md").read_text(encoding="utf-8"))[1]
# What The Architect expects to find in Claude itself: the text, and who needs it.
TEXTS = {
    b"--voice-call-helper": "the process that a call runs in; call::helper looks for its module",
    b"voiceCallServe": "how that process starts the call module",
    b"audio-capture.node": "the module that dictation loads, and the hook replaces",
    b"Ended the call.": "the answer to /voice hangup",
}
PHRASE = ("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; "
          "$f = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(48000, 'Sixteen', 'Mono'); "
          "$s.SetOutputToWaveFile($env:PHRASE, $f); $s.Speak('Hello Claude. What is seven plus five?'); $s.Dispose()")


def run(*command, timeout=90, **more):
    """Whether it went well, and the line that says why not."""
    try:
        r = subprocess.run([str(c) for c in command], capture_output=True, text=True, encoding="utf-8", errors="replace",
                           timeout=timeout, cwd=ROOT, **more)
    except (OSError, subprocess.TimeoutExpired) as e:
        return False, str(e)
    lines = [line for line in (r.stdout + r.stderr).splitlines() if line.strip()]
    if r.returncode == 0:  # cargo also reports on parts without tests
        return True, next((line for line in lines if "1 passed" in line), lines[-1] if lines else "")
    at = next((i for i, line in enumerate(lines) if any(m in line for m in ("FAIL", "panicked", "rror"))), len(lines) - 1)
    return False, " ".join(lines[at:at + 2]).strip()


def main():
    options = argparse.ArgumentParser()
    options.add_argument("--live", action="store_true")
    options.add_argument("--claude", default=shutil.which("claude.exe") or os.path.expanduser(r"~\.local\bin\claude.exe"))
    options = options.parse_args()
    failed = []

    def report(name, result, hint=""):
        well, text = result
        text = re.sub(r"^(ok|FAIL)\s+", "", text)
        print(f"{'ok  ' if well else 'FAIL'}  {name}: {text}" + (f"\n      {hint}" if hint and not well else ""), flush=True)
        if not well:
            failed.append(name)
        return well

    for name in ("architect-inject.exe", "architect_voice_hook.dll", "architect_call_hook.dll"):
        if not (RELEASE / name).is_file():
            sys.exit(f"{name} is missing. Build first: tools\\setup.ps1")
    if not shutil.which("node"):
        sys.exit("This needs Node.js")
    version = run(options.claude, "--version")[1].split(" ")[0]
    print(f"Claude Code {version}, last tested with {TESTED}\n")

    with open(options.claude, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as exe:
        for text, use in TEXTS.items():
            report(f"claude.exe has {text.decode()!r}", (exe.find(text) >= 0, use))

    folder = Path(tempfile.mkdtemp(prefix="architect-update-"))
    try:
        capture, call = folder / "audio-capture.node", folder / "voice-call.node"
        found = run(sys.executable, ROOT / "tools/extract_addons.py", folder, options.claude)
        if report("sound modules", (found[0], "both taken out of claude.exe" if found[0] else found[1]),
                  "See docs/voice-injection.md, Native module"):
            exports = "const m = require(process.argv[1]); process.exit(typeof m.voiceCallServe == 'function' ? 0 : 1)"
            report("call module", (run("node", "-e", exports, call)[0], "exports voiceCallServe"))
            # They do not share anything, so they run at the same time.
            with concurrent.futures.ThreadPoolExecutor() as at_once:
                smoke = at_once.submit(run, "node", ROOT / "tests/smoke.js", capture, call)
                calls = [at_once.submit(run, sys.executable, ROOT / "tests/call.py", call, when) for when in ("before", "during")]
                report("dictation hook", smoke.result(), "See docs/voice-injection.md")
                for result in calls:
                    report("call hook", result.result(), "See docs/voice-calls.md, If a Claude update breaks it")
        if options.live:
            phrase = folder / "phrase.wav"
            made = run("powershell", "-NoProfile", "-Command", PHRASE, env={**os.environ, "PHRASE": str(phrase)})
            if not phrase.is_file():
                report("a spoken phrase", (False, made[1]))
            own = ROOT / ".toolchain"
            env = {**os.environ, "ARCHITECT_TEST_PHRASE": str(phrase)}
            if own.is_dir():
                env.update(RUSTUP_HOME=str(own / "rustup"), CARGO_HOME=str(own / "cargo"))
            for name, test in (("real prompt and keys", "types_and_talks"), ("real call", "claude_hears_a_program")):
                report(name, run(ROOT / "cargo.cmd", "test", "--release", "-p", "architect", "--lib", test, "--", "--ignored",
                                 timeout=400, env=env))
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    if failed:
        sys.exit(f"\n{len(failed)} failed")
    print("\nPASS" + ("" if options.live else ". Claude's own commands and screen are only checked with --live"))


main()
