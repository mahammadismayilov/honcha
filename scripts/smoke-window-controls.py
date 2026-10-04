"""Click the actual GPUI chrome under Linux X11 with a window manager.

Use a disposable DISPLAY with a WM (e.g. Openbox). Tests own disposable notes.
Windows commands have a separate native Win32 regression test in native.rs.
"""
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

root = Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory(prefix="opencopper-controls-") as tmp:
    env = {**os.environ, "OPENCOPPER_DATA_DIR": tmp, "RUST_LOG": "warn"}
    log = Path(tmp, "app.log").open("w")
    app = sp.Popen([str(root / "target/debug/opencopper")], env=env, stdout=log, stderr=log)
    def run(*args):
        return sp.check_output([*map(str, args)], env=env, text=True)
    def x(*args):
        run("xdotool", *args)
    def geometry():
        return {k: int(v) for k, v in (line.split("=") for line in run("xdotool", "getwindowgeometry", "--shell", window).splitlines()) if k in ["X", "Y", "WIDTH", "HEIGHT"]}
    def wait(predicate, label):
        for _ in range(50):
            if predicate():
                print("PASS:", label, flush=True)
                return
            time.sleep(.1)
        raise AssertionError(label)
    def click(offset):
        x("mousemove", "--window", window, geometry()["WIDTH"] - offset, 29)
        time.sleep(.12)
        x("click", 1)
        time.sleep(.25)
    try:
        window = None
        for _ in range(100):
            result = sp.run(["xdotool", "search", "--onlyvisible", "--all", "--pid", str(app.pid), "--name", "^OpenCopper$"], env=env, capture_output=True, text=True)
            if result.returncode == 0:
                window = result.stdout.splitlines()[-1]
                break
            assert app.poll() is None, Path(tmp, "app.log").read_text()
            time.sleep(.1)
        assert window
        x("windowactivate", "--sync", window)
        time.sleep(1)
        # Settings opens a separate window and must consume its own press.
        before = geometry()
        x("mousemove", "--window", window, geometry()["WIDTH"] - 126, 29)
        x("click", 1)
        time.sleep(.3)
        settings = run("xdotool", "search", "--onlyvisible", "--all", "--pid", app.pid,
                       "--name", "^OpenCopper Settings$").splitlines()
        assert len(settings) == 1, "Settings must open exactly one separate window"
        assert geometry() == before, "Settings press started dragging"
        print("PASS: settings opens separately without dragging the notes window", flush=True)
        x("windowactivate", "--sync", settings[0])
        x("key", "Escape")
        time.sleep(.3)
        x("windowactivate", "--sync", window)
        click(90)
        wait(lambda: "Iconic" in run("xprop", "-id", window, "WM_STATE"), "rendered minimize button iconifies the window")
        x("windowmap", window)
        x("windowactivate", "--sync", window)
        time.sleep(.3)
        click(60)
        wait(lambda: "_NET_WM_STATE_MAXIMIZED_VERT" in run("xprop", "-id", window, "_NET_WM_STATE"), "rendered maximize button maximizes the window")
        click(60)
        wait(lambda: "_NET_WM_STATE_MAXIMIZED_VERT" not in run("xprop", "-id", window, "_NET_WM_STATE"), "rendered restore button restores the window")
        before = geometry()
        x("mousemove", "--window", window, 140, 51)
        x("mousedown", 1)
        time.sleep(.15)
        x("mousemove_relative", "--", 70, 50)
        time.sleep(.15)
        x("mouseup", 1)
        wait(lambda: geometry()["X"] != before["X"] or geometry()["Y"] != before["Y"], "dragging the header moves the actual window")
        click(30)
        wait(lambda: app.poll() is not None, "rendered close button closes the Linux window")
    finally:
        if app.poll() is None:
            app.terminate()
            app.wait(timeout=10)
        log.close()
