"""Exercise the actual settings window on disposable X11 data with a WM."""
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

root = Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory(prefix="opencopper-settings-") as data:
    env = {**os.environ, "OPENCOPPER_DATA_DIR": data, "RUST_LOG": "warn"}
    log = Path(data, "app.log").open("w")
    app = None

    def x(*args):
        return sp.check_output(["xdotool", *map(str, args)], env=env, text=True)

    def windows(title):
        result = sp.run(["xdotool", "search", "--onlyvisible", "--all", "--pid", str(app.pid),
                         "--name", f"^{title}$"], env=env, capture_output=True, text=True)
        return result.stdout.splitlines() if result.returncode == 0 else []

    def wait(condition):
        for _ in range(100):
            assert app.poll() is None, Path(data, "app.log").read_text()
            if condition():
                return
            time.sleep(.1)
        raise AssertionError(Path(data, "app.log").read_text())

    def read():
        return json.loads(Path(data, "notes.json").read_text())

    def click(window, left, top):
        x("windowactivate", "--sync", window)
        x("mousemove", "--window", window, left, top)
        x("click", 1)
        time.sleep(.2)

    def open_settings():
        click(main, 234, 29)
        wait(lambda: len(windows("OpenCopper Settings")) == 1)
        settings = windows("OpenCopper Settings")[0]
        x("windowactivate", "--sync", settings)
        time.sleep(.3)
        return settings

    def start():
        global app
        app = sp.Popen([str(root / "target/debug/opencopper")], env=env, stdout=log, stderr=log)
        wait(lambda: len(windows("OpenCopper")) == 1)
        window = windows("OpenCopper")[0]
        x("windowactivate", "--sync", window)
        time.sleep(1)
        return window

    try:
        main = start()
        x("key", "ctrl+n")
        x("type", "--clearmodifiers", "Existing note")
        x("key", "ctrl+Return")
        wait(lambda: len(read()["notes"]) == 1)
        x("key", "ctrl+n")
        x("type", "--clearmodifiers", "Draft kept while settings is open")
        geometry = x("getwindowgeometry", "--shell", main)
        settings = open_settings()
        assert settings != main
        assert x("getwindowgeometry", "--shell", main) == geometry
        print("PASS: gear opens a separate window without moving or replacing notes", flush=True)

        # Reactivate the main window so an overlapping settings window cannot
        # intercept the gear click. Repeated opens must reuse the same HWND.
        assert open_settings() == settings
        assert x("getactivewindow").strip() == settings
        print("PASS: repeated gear click focuses the existing settings window", flush=True)

        for top, key, value in [(172, "always_on_top", True), (288, "double_shift", False),
                                (353, "right_shift_toggle", False)]:
            click(settings, 427, top)
            wait(lambda: read()["settings"][key] is value)
        print("PASS: all three settings switches persist immediately", flush=True)
        sp.run(["import", "-window", settings, "/tmp/opencopper-settings-general-0110.png"], env=env, check=True)

        click(settings, 140, 81)
        sp.run(["import", "-window", settings, "/tmp/opencopper-settings-shortcuts-0110.png"], env=env, check=True)
        from PIL import Image
        # General's blue switch is replaced by the keyboard-help card.
        assert Image.open("/tmp/opencopper-settings-shortcuts-0110.png").getpixel((427, 288))[:3] != (0, 122, 255)
        print("PASS: shortcut help opens in its own settings tab", flush=True)

        x("key", "Escape")
        wait(lambda: not windows("OpenCopper Settings"))
        assert windows("OpenCopper") == [main]
        x("windowactivate", "--sync", main)
        x("key", "ctrl+n")
        x("key", "ctrl+Return")
        wait(lambda: len(read()["notes"]) == 2)
        assert read()["notes"][-1]["text"] == "Draft kept while settings is open"
        print("PASS: Escape closes settings and preserves the unsaved notes draft", flush=True)

        settings = open_settings()
        click(settings, 446, 35)
        wait(lambda: not windows("OpenCopper Settings"))
        assert windows("OpenCopper") == [main]
        settings = open_settings()
        assert len(windows("OpenCopper Settings")) == 1
        print("PASS: settings close affects only settings and the window can reopen", flush=True)

        x("windowactivate", "--sync", settings)
        x("key", "Escape")
        x("windowactivate", "--sync", main)
        # Notes commands remain available in the header's context menu.
        x("mousemove", "--window", main, 120, 52)
        x("click", 3)
        x("key", "Down", "Down", "Return")
        time.sleep(.3)
        x("type", "--clearmodifiers", "Research")
        click(main, 325, 78)
        wait(lambda: any(section["name"] == "Research" for section in read()["sections"]))
        print("PASS: header context menu still creates a notes section", flush=True)

        app.terminate()
        app.wait(timeout=10)
        main = start()
        settings = open_settings()
        assert read()["settings"]["always_on_top"] is True
        assert read()["settings"]["double_shift"] is False
        assert read()["settings"]["right_shift_toggle"] is False
        sp.run(["import", "-window", settings, "/tmp/opencopper-settings-persisted-0110.png"], env=env, check=True)
        image = Image.open("/tmp/opencopper-settings-persisted-0110.png")
        assert image.getpixel((423, 172))[:3] == (0, 122, 255)
        assert image.getpixel((435, 288))[:3] == (197, 203, 208)
        print("PASS: reopening the app restores preferences in the actual settings UI", flush=True)
    except Exception:
        log.flush()
        Path("/tmp/opencopper-settings-failure.log").write_text(Path(data, "app.log").read_text())
        if windows("OpenCopper Settings"):
            sp.run(["import", "-window", windows("OpenCopper Settings")[0],
                    "/tmp/opencopper-settings-failure.png"], env=env)
        raise
    finally:
        if app is not None and app.poll() is None:
            app.terminate()
            app.wait(timeout=10)
        log.close()
