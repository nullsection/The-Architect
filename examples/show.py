"""Shows an HTML file on the display of The Architect, which must be open.

Usage: python examples/show.py page.html [title]
"""
import json, os, pathlib, sys, urllib.error, urllib.request

if len(sys.argv) < 2:
    sys.exit(__doc__)
page = pathlib.Path(sys.argv[1])
file = os.environ.get("ARCHITECT_API_FILE") or pathlib.Path(os.environ["LOCALAPPDATA"], "Architect", "api.json")
try:
    api = json.loads(pathlib.Path(file).read_text(encoding="utf-8"))
except FileNotFoundError:
    sys.exit("The Architect is not open")

item = {
    "type": "web",
    "title": sys.argv[2] if len(sys.argv) > 2 else page.stem,
    # Showing it again replaces it.
    "key": "example-" + page.stem,
    "data": {"html": page.read_text(encoding="utf-8")},
}
session = os.environ.get("CLAUDE_CODE_SESSION_ID") or os.environ.get("CODEX_THREAD_ID")
if session:
    item["session"] = session
headers = {"Authorization": "Bearer " + api["key"], "Content-Type": "application/json"}
request = urllib.request.Request(api["url"] + "/v1/items", json.dumps(item).encode(), headers)
try:
    with urllib.request.urlopen(request, timeout=20) as answer:
        print("Shown as item", json.load(answer)["id"])
except urllib.error.HTTPError as error:
    sys.exit(error.read().decode())
except urllib.error.URLError:
    sys.exit("The Architect is not open")
