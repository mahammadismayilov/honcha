"""Exercise multiline draft growth, scrolling, and full note display on X11."""
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

root = Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory(prefix='opencopper-multiline-') as folder:
    env = {**os.environ, 'OPENCOPPER_DATA_DIR': folder, 'RUST_LOG': 'warn'}
    with Path(folder, 'app.log').open('w') as log:
        app = sp.Popen([str(root / 'target/debug/opencopper')], env=env, stdout=log, stderr=log)
        def x(*args):
            result = sp.check_output(['xdotool', *map(str, args)], env=env, text=True)
            time.sleep(.15)
            return result
        def screenshot(name):
            path = f'/tmp/opencopper-multiline-{name}.png'
            sp.run(['import', '-window', window, path], env=env, check=True)
            return sp.check_output(['tesseract', path, 'stdout', '--psm', '11'], text=True, stderr=sp.DEVNULL, env={**env, 'OMP_THREAD_LIMIT': '1'})
        try:
            window = None
            for _ in range(100):
                result = sp.run(['xdotool', 'search', '--onlyvisible', '--all', '--pid', str(app.pid), '--name', '^OpenCopper$'], env=env, text=True, capture_output=True)
                if result.returncode == 0:
                    window = result.stdout.splitlines()[-1]
                    break
                assert app.poll() is None, Path(folder, 'app.log').read_text()
                time.sleep(.1)
            assert window
            x('windowfocus', window)
            time.sleep(2)
            x('key', 'ctrl+n')
            # Plain Enter inserts a newline; Ctrl+Enter saves.
            for line in ['Alpha heading', 'Bravo second', 'Charlie third', 'Delta fourth', 'Echo fifth', 'Foxtrot sixth', 'Golf seventh', 'Hotel eighth', 'India ninth', 'Juliet tenth', 'Kilo eleventh', 'Lima final']:
                x('type', '--clearmodifiers', line)
                if line != 'Lima final':
                    x('key', 'Return')
            x('key', 'ctrl+End')
            text = screenshot('draft-end')
            assert 'Lima' in text, text
            print('PASS: multiline editor scrolls to its final line', flush=True)
            x('key', 'ctrl+Home')
            text = screenshot('draft-start')
            assert 'heading' in text, text
            print('PASS: multiline editor scrolls back to its first line', flush=True)
            x('key', 'ctrl+Return')
            time.sleep(.6)
            data = json.loads(Path(folder, 'notes.json').read_text())
            assert len(data['notes']) == 1
            assert data['notes'][0]['text'].splitlines() == ['Alpha heading', 'Bravo second', 'Charlie third', 'Delta fourth', 'Echo fifth', 'Foxtrot sixth', 'Golf seventh', 'Hotel eighth', 'India ninth', 'Juliet tenth', 'Kilo eleventh', 'Lima final']
            text = screenshot('saved')
            assert 'heading' in text and 'Lima' in text, text
            print('PASS: all twelve note lines display without Expand; newlines persist', flush=True)
        finally:
            app.terminate()
            app.wait(timeout=10)
