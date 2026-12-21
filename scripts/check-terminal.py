#!/usr/bin/env python3
"""Drive LazyDefra in a disposable PTY. See docs/compatibility.md for recording."""
import argparse
import contextlib
import difflib
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time
import tomllib

import pyte

WINDOWS = sys.platform == 'win32'
if WINDOWS:
    from winpty import PtyProcess
else:
    from ptyprocess import PtyProcess

ROOT = Path(__file__).resolve().parents[1]
STAR = ROOT / 'examples/scenarios/star.toml'


def input_mode():
    if WINDOWS:
        import ctypes
        import msvcrt
        flags = ctypes.c_ulong()
        handle = ctypes.c_void_p(msvcrt.get_osfhandle(0))
        if not ctypes.windll.kernel32.GetConsoleMode(handle, ctypes.byref(flags)):
            raise ctypes.WinError()
        return flags.value & 7  # processed, line and echo input
    import termios
    return termios.tcgetattr(0)


def session(command):
    # Stay in the same console to check what a shell inherits after LazyDefra exits.
    before = input_mode()
    subprocess.run(command, check=True, timeout=35)
    if before != input_mode():
        raise RuntimeError('terminal input mode not restored')
    print('\nINPUT RESTORED', flush=True)


class Terminal:
    def __init__(self, root, command, env):
        cols, rows = 64, 18
        self.screen = pyte.Screen(cols, rows)
        self.stream = pyte.ByteStream(self.screen)
        self.raw = bytearray()
        self.child = PtyProcess.spawn(
            [sys.executable, str(Path(__file__).resolve()), '--session', *map(str, command)],
            cwd=str(root), env=env, dimensions=(rows, cols))

    def resize(self, cols, rows):
        self.screen.resize(lines=rows, columns=cols)
        self.child.setwinsize(rows, cols)

    def send(self, keys, marker):
        if keys:
            self.child.write(keys if WINDOWS else keys.encode())
        # Wait for the requested state AND drain its final paint, not a fixed delay.
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            ready = marker in '\n'.join(self.screen.display)
            if not select.select([self.child], [], [], 0.08 if ready else 0.3)[0]:
                if ready:
                    return
                continue
            try:
                data = self.child.read(65536)
            except EOFError:
                if ready:
                    return
                break
            if WINDOWS:
                data = data.encode()
            self.raw.extend(data)
            self.stream.feed(data)
        raise RuntimeError(f'Missing {marker!r}:\n' + '\n'.join(self.screen.display))

    def finish(self, keys):
        self.send(keys, 'INPUT RESTORED')
        if not WINDOWS:
            for mode in (b'1049', b'2004'):  # alternate screen and bracketed paste
                control = b'\033[?' + mode
                assert self.raw.rfind(control + b'l') > self.raw.rfind(control + b'h') >= 0

    def close(self):
        self.child.close(force=True)


def snapshot(screen, record, name='playground', origin=None):
    if WINDOWS:  # ConPTY reflows cells; check its visible states instead.
        return
    path = ROOT / 'tests/screens' / f'{name}-{screen.columns}x{screen.lines}.txt'
    rows = screen.display
    if name == 'targets':
        # Only the approval dialog is stable; the panels behind it include paths and errors.
        top = next(i for i, line in enumerate(rows) if 'Review targets' in line)
        left = rows[top].rindex('╭', 0, rows[top].index('Review targets'))
        right = rows[top].index('╮', left) + 1
        bottom = next(i for i in range(top + 1, len(rows)) if rows[i][left] == '╰')
        rows = [line[left:right] for line in rows[top:bottom + 1]]
    actual = ''.join(line.rstrip() + '\n' for line in rows)
    if origin:
        assert origin in actual
        actual = actual.replace(origin, 'http://127.0.0.1:PORT_')
    if record:
        path.parent.mkdir(exist_ok=True)
        path.write_text(actual, encoding='utf-8', newline='\n')
    else:
        expected = path.read_text(encoding='utf-8')
        if actual != expected:
            raise RuntimeError(''.join(difflib.unified_diff(
                expected.splitlines(True), actual.splitlines(True), str(path), 'terminal')))


def replay(root, binary, env, record):
    frames = []
    with contextlib.closing(Terminal(root, [binary, '--playground', STAR], env)) as term:
        def capture(keys, marker, caption):
            term.send(keys, marker)
            if record:
                from render_terminal import render
                frames.append(render(term.screen, caption))

        capture('', 'Home Reset view', 'Review a five-node Star at 64 × 18')
        snapshot(term.screen, record)
        term.resize(56, 16)
        term.send('', 'resize to 64')
        term.resize(110, 32)
        capture('', 'Home Reset view', 'Resize to see the complete recipe')
        capture('a', 'Replay all four steps', 'a    Review the run before starting any nodes')
        snapshot(term.screen, record)
        capture('n', 'a Replay all', 'n    Cancel the run')
        capture('e', 'Export scenario', 'e    Inspect the portable recipe')
        capture('y', 'Saved ./lazydefra-replay.toml', 'y    Save a new file')
        saved = root / 'lazydefra-replay.toml'
        assert tomllib.loads(saved.read_text()) == tomllib.loads(STAR.read_text())
        saved.write_text('# keep my file\n')
        term.send('e', 'Export scenario')
        term.send('y', 'Failed')
        assert saved.read_text() == '# keep my file\n'
        term.finish('q')
    if record:
        from render_terminal import save
        save(frames, ROOT / 'docs/assets')


def approvals(term, origin, record):
    query = '{ Book { title } }'
    term.send('g', 'Variables')
    term.send('\x15' + query, query)  # Ctrl-U clears the prior draft
    term.send('\x12', 'Review GraphQL')  # Ctrl-R
    snapshot(term.screen, record, 'graphql', origin)
    term.send('n', 'Variables · JSON')
    term.send('\x1b', 'Ctrl-P')
    term.send('Wa', '2 marked')
    term.send('g', 'SKIP (read-only)')
    text = '\n'.join(term.screen.display)
    assert f'RUN  alpha · {origin}' in text and 'SKIP (read-only) observer' in text and query in text
    snapshot(term.screen, record, 'targets', origin)
    term.send('n', '2 marked')
    term.send('\x1b', 'Ctrl-P')


def late_reply(term, parent):
    term.send(':storage stats\r', 'Run CLI?')
    term.send('y', 'Running')
    with parent.accept()[0] as cli:
        cli.settimeout(5)
        assert cli.makefile('rb').read(7) == b'pending'
        term.send('1j', 'READ ONLY')
        cli.sendall(b'1')
        assert cli.recv(1) == b''
    term.send('g', 'Read-only profile')
    assert 'alpha-only reply' not in '\n'.join(term.screen.display)
    term.send('k', 'alpha-only reply')


def workspace(root, binary, env, record):
    owned = root / ('owned node.exe' if WINDOWS else 'owned node')
    subprocess.run(['rustc', '--edition=2024', ROOT / 'tests/fixtures/owned.rs', '-o', owned], check=True)
    with socket.socket() as offline, socket.socket() as parent:
        offline.bind(('127.0.0.1', 0))  # reserve the port without servicing HTTP
        parent.bind(('127.0.0.1', 0))
        parent.listen()
        parent.settimeout(6)
        env['TEST_PARENT_PORT'] = str(parent.getsockname()[1])
        origin = f'http://127.0.0.1:{offline.getsockname()[1]}'
        path = root / 'my workspace.toml'
        config = f'''format_version = 1
binary = {json.dumps(str(owned), ensure_ascii=False)}
refresh_seconds = 3600
[[nodes]]
name = "alpha"
url = "{origin}"
rootdir = "~/managed data"
[[nodes]]
name = "observer"
url = "{origin}"
readonly = true
'''
        path.write_text(config, encoding='utf-8')
        with contextlib.closing(Terminal(root, [binary, '-c', path], env)) as term:
            term.send('', 'Unavailable')
            term.send('j', 'READ ONLY')
            term.send('g', 'Read-only profile')
            term.send('k', 'alpha  http')
            approvals(term, origin, record)
            term.resize(110, 32)
            term.send('', 'Refresh  q Quit')  # wait for the wide footer before typing
            approvals(term, origin, record)
            late_reply(term, parent)
            term.send('s', 'Child started')
            with parent.accept()[0] as child:
                child.settimeout(5)
                assert child.makefile('rb').read(7) == b'started'
                term.send('q', 'Quit and stop')
                term.send('n', 'Child started')
                assert not select.select([child], [], [], 0)[0], 'cancel stopped the child'
                term.send('q', 'Quit and stop')
                term.finish('y')
                try:
                    assert child.recv(1) == b'', 'child still active'
                except ConnectionResetError:  # force-stop on Windows
                    pass
        assert path.read_text(encoding='utf-8') == config


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('--record', action='store_true', help='replace snapshots and render guide media on Linux')
    args = parser.parse_args()
    if args.record and sys.platform != 'linux':
        parser.error('record on Linux')
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='lazydefra terminal ') as tmp:
        env = {k: v for k, v in os.environ.items() if k.upper() in ('PATH', 'SYSTEMROOT', 'WINDIR', 'PATHEXT')}
        env.update(HOME=tmp, USERPROFILE=tmp, XDG_CONFIG_HOME=tmp, TEMP=tmp, TMP=tmp,
                   LANG='en_US.UTF-8', TERM='xterm-256color', PYTHONUTF8='1')
        replay(Path(tmp), binary, env, args.record)
        workspace(Path(tmp), binary, env, args.record)
    print('PTY passed: 64x18, resize, 110x32, replay, no-clobber export, GraphQL, batch, read-only, late CLI reply, stop, restore')


if __name__ == '__main__':
    if sys.argv[1:2] == ['--session']:
        session(sys.argv[2:])
    else:
        main()
