"""Runs the examples in docs/api.md, docs/display.md and docs/themes.md against a real Architect window.

Usage: python tests/docs.py [architect.exe]

The window gets its own api.json, so an open Architect is not disturbed. It is
ended within seconds, before it would save any settings. No agent is started.
"""
import base64, json, os, pathlib, re, subprocess, sys, tempfile, time, urllib.error, urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
SAMPLE = "D:/renders/kitchen.png"
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")


def blocks(name, language):
    text = (ROOT / "docs" / name).read_text(encoding="utf-8")
    found = re.findall(r"^```(\w*)\n(.*?)^```", text, re.M | re.S)
    return [body for kind, body in found if kind == language]


def main():
    exe = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/release/architect.exe").resolve()
    # A browser that is still closing can hold a file a little longer.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        folder = pathlib.Path(folder)
        picture = folder / "kitchen.png"
        picture.write_bytes(PNG)
        # The examples look below LOCALAPPDATA, like anyone would.
        env = dict(os.environ, LOCALAPPDATA=str(folder))
        for name in ("ARCHITECT_API_FILE", "CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID"):
            env.pop(name, None)
            os.environ.pop(name, None)
        window = subprocess.Popen([exe, "--fresh"], env=env)
        try:
            check(exe, folder / "Architect" / "api.json", env, picture.as_posix())
        finally:
            window.kill()
            window.wait()
    print("PASS")


def ok(what):
    print("ok  ", what, flush=True)


def check(exe, file, env, picture):
    until = time.time() + 15
    while not file.exists():
        assert time.time() < until, "The Architect did not write api.json"
        time.sleep(0.1)
    time.sleep(0.3)
    api = json.loads(file.read_text())

    def call(method, path, body=None, key=api["key"], **headers):
        data = None if body is None else json.dumps(body).encode()
        headers = {"Authorization": "Bearer " + key, **headers}
        request = urllib.request.Request(api["url"] + path, data, headers, method=method)
        try:
            with urllib.request.urlopen(request, timeout=10) as answer:
                return answer.status, json.load(answer)
        except urllib.error.HTTPError as e:
            text = e.read().decode()
            return e.code, json.loads(text) if text.startswith("{") else text

    # Every type has an example, and each is accepted.
    shown = [json.loads(b) for b in blocks("display.md", "json")]
    for item in shown:
        if item["data"].get("path") == SAMPLE:
            item["data"]["path"] = picture
        status, answer = call("POST", "/v1/items", item)
        assert status == 200, (item["title"], answer)
    types = {t["type"] for t in call("GET", "/v1")[1]["types"]}
    assert types <= {i["type"] for i in shown}, types
    listed = {i["title"] for i in call("GET", "/v1/items")[1]["items"]}
    assert listed == {i["title"] for i in shown}
    ok(f"display.md: {len(shown)} examples, all {len(types)} types")

    # In order, since later examples use names from earlier ones.
    names = {}
    os.environ["LOCALAPPDATA"] = env["LOCALAPPDATA"]
    python = [b for b in blocks("api.md", "python") if "while True" not in b]
    for code in python:
        exec(compile(code.replace(SAMPLE, picture), "docs/api.md", "exec"), names)
    items = call("GET", "/v1/items")[1]["items"]
    revisions = {i["key"]: i["revision"] for i in items if i["key"]}
    assert (revisions["kitchen"], revisions["preview"]) == (2, 3), revisions
    ok(f"api.md: {len(python)} Python examples")

    # The files as shown, which the window should pick up by itself.
    mine = file.parent / "themes" / "From files"
    mine.mkdir(parents=True)
    (mine / "background.wgsl").write_text(blocks("themes.md", "wgsl")[0], encoding="utf-8")
    (mine / "theme.json").write_text(blocks("themes.md", "json")[0], encoding="utf-8")
    until = time.time() + 10
    while "From files" not in {t["name"] for t in call("GET", "/v1/themes")[1]["themes"]}:
        assert time.time() < until, call("GET", "/v1/themes")[1]["problems"]
        time.sleep(0.2)
    for code in blocks("themes.md", "python"):
        exec(compile(code, "docs/themes.md", "exec"), names)
    themes = call("GET", "/v1/themes")[1]
    assert not themes["problems"] and "Embers" not in {t["name"] for t in themes["themes"]}, themes["problems"]
    documented = (ROOT / "docs/api.md").read_text(encoding="utf-8")
    assert set(themes) == {"current", "folder", "problems", "themes"}
    assert all(f'"{field}"' in documented for field in themes["themes"][0]), themes["themes"][0]
    count = len([t for t in themes["themes"] if t["name"] != "From files"])
    assert f"comes with {count} themes" in (ROOT / "docs/themes.md").read_text(encoding="utf-8"), count
    status, answer = call("POST", "/v1/themes", {"name": "Nebula", "foreground": "#ffffff"})
    assert status == 400, answer
    ok("themes.md: files, shader and Python example")
    for code in blocks("api.md", "powershell"):
        run = subprocess.run(["powershell", "-NoProfile", "-Command", "$ErrorActionPreference='Stop';" + code],
                             env=env, stdout=subprocess.DEVNULL)
        assert run.returncode == 0
    assert any(i["title"] == "Hello" for i in call("GET", "/v1/items")[1]["items"])
    ok("api.md: PowerShell example")

    status, made = call("POST", "/v1/items", {"type": "progress", "data": {"value": 0.1, "status": "go"}})
    item = f"/v1/items/{made['id']}"
    for change, result in (({"value": 0.5}, {"value": 0.5, "status": "go"}), ({"status": None}, {"value": 0.5})):
        assert call("PATCH", item, {"data": change})[0] == 200
        now = call("GET", item)[1]["data"]
        assert now == result, now
    assert call("PATCH", item, {"look": "dos"})[0] == 200
    assert call("GET", item)[1]["look"] == "dos"
    network = {"type": "image", "data": {"path": r"\\server\share\a.png"}}
    disguised = {"type": "web", "data": {"url": "https://bank.example@evil.example"}}
    errors = [
        (400, True, call("POST", "/v1/items", {"type": "text", "data": {"text": "x"}, "titel": "x"})),
        (400, True, call("PATCH", item, {"data": {"value": "x"}})),
        (400, True, call("PATCH", item, {"title": 5})),
        (400, True, call("POST", "/v1/items", network)),
        (400, True, call("POST", "/v1/items", disguised)),
        (401, True, call("GET", "/v1", key="wrong")),
        (403, True, call("GET", "/v1", Origin="https://evil.example")),
        (403, True, call("GET", "/v1", Host="evil.example")),
        (404, True, call("GET", "/v1/items/1")),
        (404, True, call("GET", "/v2")),
        (400, True, call("GET", "/v1/items/abc")),
        (405, True, call("PUT", item, {})),
    ]
    for expected, is_json, (status, answer) in errors:
        assert status == expected, (expected, status, answer)
        assert bool(isinstance(answer, dict) and answer["error"]) == is_json, (status, answer)
    assert call("DELETE", item)[1] == {"removed": made["id"]}
    ok(f"changes, and {len(errors)} errors")

    # The helper, with the messages from api.md.
    lines = next(b for b in blocks("api.md", "") if '"tools/list"' in b)
    helper = subprocess.Popen([exe, "--mcp"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True, encoding="utf-8")
    answers = {}
    try:
        helper.stdin.write(lines)
        helper.stdin.flush()
        while 3 not in answers:
            answer = json.loads(helper.stdout.readline())
            answers[answer.get("id")] = answer["result"]
    finally:
        helper.kill()
        helper.wait()
    documented = (ROOT / "docs/api.md").read_text(encoding="utf-8").split("## MCP reference")[1]
    for tool in answers[2]["tools"]:
        row = next(r for r in documented.splitlines() if r.startswith(f"| `{tool['name']}` |"))
        for name in tool["inputSchema"]["properties"]:
            assert f"`{name}`" in row, (tool["name"], name)
        for name in tool["inputSchema"]["required"]:
            assert f"**`{name}`**" in row, (tool["name"], name)
    assert not answers[3].get("isError"), answers[3]
    assert "id" in json.loads(answers[3]["content"][0]["text"])
    ok(f"MCP: {len(answers[2]['tools'])} tools as documented, and show works")


main()
