"""Exercise the real GPUI app under an existing Linux X11 display.

Run after cargo build, with xdotool, xclip and ImageMagick's import on PATH.
Uses disposable data; never opens or modifies the user's notes.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
for name in ("xdotool", "xclip", "import"):
    if not shutil.which(name):
        raise SystemExit(f"Missing test tool: {name}")
temporary = tempfile.TemporaryDirectory(prefix="opencopper-ui-")
data = Path(temporary.name)
env = {**os.environ, "OPENCOPPER_DATA_DIR": str(data), "RUST_LOG": "warn"}
log = (data / "app.log").open("w")
app = subprocess.Popen([str(ROOT / "target/debug/opencopper")], env=env, stdout=log, stderr=log)

def x(*args):
    subprocess.run(["xdotool", *map(str, args)], env=env, check=True)
    time.sleep(0.15)

def read():
    return json.loads((data / "notes.json").read_text())

def expect(predicate, label):
    for _ in range(30):
        if predicate():
            print(f"PASS: {label}")
            return
        time.sleep(0.1)
    subprocess.run(["import", "-window", window, "/tmp/opencopper-smoke-failure.png"], env=env)
    shutil.copyfile(data / "app.log", "/tmp/opencopper-smoke-failure.log")
    raise AssertionError(f"{label}; saved state: {read()}")

try:
    window = None
    for _ in range(100):
        if app.poll() is not None:
            raise RuntimeError((data / "app.log").read_text())
        result = subprocess.run(["xdotool", "search", "--onlyvisible", "--all", "--pid", str(app.pid), "--name", "^OpenCopper$"], env=env, capture_output=True, text=True)
        if result.returncode == 0:
            window = result.stdout.splitlines()[-1]
            break
        time.sleep(0.1)
    assert window, "Window did not open"
    x("windowfocus", window)
    # The OS window exists before Vulkan shaders and the first UI frame are ready.
    # Focus the composer directly after giving the software renderer time to initialize.
    time.sleep(1)
    x("mousemove", "--window", window, 160, 610)
    x("click", 1)
    for text in ("First prompt", "Second prompt"):
        x("key", "ctrl+n")
        x("type", "--clearmodifiers", text)
        x("key", "ctrl+Return")
    expect(lambda: len(read()["notes"]) == 2, "native input and Ctrl+Enter save two prompts")
    x("key", "ctrl+k")
    x("type", "--clearmodifiers", "Second")
    x("mousemove", "--window", window, 150, 125)
    x("click", 1)
    x("key", "ctrl+c")
    text = subprocess.check_output(["xclip", "-selection", "clipboard", "-o"], env=env, text=True)
    assert text == "Second prompt", text
    print("PASS: search filters the actual UI and selected text copies")
    # Exercise the GPUI popup itself, not only the keyboard copy action.
    subprocess.run(["xclip", "-selection", "clipboard"], input="sentinel", env=env, text=True, check=True)
    x("click", 3)
    x("key", "Down")
    x("key", "Return")
    text = subprocess.check_output(["xclip", "-selection", "clipboard", "-o"], env=env, text=True)
    assert text == "Second prompt", text
    print("PASS: right-click menu copies the selected note")
    x("key", "ctrl+k")
    x("key", "ctrl+a")
    x("key", "BackSpace")
    x("mousemove", "--window", window, 150, 125)
    x("click", 1)
    x("keydown", "ctrl")
    x("mousemove", "--window", window, 150, 170)
    x("click", 1)
    x("keyup", "ctrl")
    x("key", "ctrl+c")
    text = subprocess.check_output(["xclip", "-selection", "clipboard", "-o"], env=env, text=True)
    assert text == "- First prompt\n- Second prompt", text
    print("PASS: multiple selected notes copy as an ordered list")
    x("key", "ctrl+m")
    expect(lambda: len(read()["notes"]) == 1 and read()["notes"][0]["text"] == "First prompt\n\nSecond prompt", "UI merge persists full text")
    x("mousemove", "--window", window, 37, 123)
    x("click", 1)
    expect(lambda: read()["notes"][0]["done"], "UI task completion persists")
    x("key", "ctrl+n")
    x("mousemove", "--window", window, 175, 615)
    x("click", 1)
    x("mousemove", "--window", window, 90, 280)
    x("mousedown", 1)
    x("mousemove", "--window", window, 200, 300)
    x("mousemove", "--window", window, 290, 240)
    x("mouseup", 1)
    x("mousemove", "--window", window, 290, 460)
    x("click", 1)
    x("key", "ctrl+n")
    x("type", "--clearmodifiers", "Sketch prompt")
    x("key", "ctrl+Return")
    expect(lambda: len(read()["notes"]) == 2 and len(read()["notes"][-1]["attachments"]) == 1, "native sketch attaches to a saved prompt")
    attachment = read()["notes"][-1]["attachments"][0]
    assert (data / "attachments" / attachment["id"]).read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
    print("PASS: sketch is a PNG in the local attachment folder")
    app.terminate()
    app.wait(timeout=10)
    app = subprocess.Popen([str(ROOT / "target/debug/opencopper")], env=env, stdout=log, stderr=log)
    time.sleep(1)
    assert app.poll() is None
    assert len(read()["notes"]) == 2 and read()["notes"][0]["done"]
    print("PASS: app restarts with saved notes, completion, and attachments")
finally:
    if app.poll() is None:
        app.terminate()
        app.wait(timeout=10)
    log.close()
    temporary.cleanup()
