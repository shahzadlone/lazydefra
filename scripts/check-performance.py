#!/usr/bin/env python3
"""Offline Linux release check (Python 3.11+): pass the compiled LazyDefra path."""

import argparse
import asyncio
from collections import Counter
from contextlib import AsyncExitStack
from http.client import parse_headers
import io
import json
import math
import os
from pathlib import Path
import pty
import re
import subprocess
import tempfile
import termios
import time


PROFILES = 32
COLLECTIONS = 50_000
OFFSETS = [0, 10, 20]
HEALTH = '/health-check'
VERSION = '/api/v1/version'
CATALOG = '/api/v1/collections'
TABLE = 'Table00000'


class Fixture:
    """Distinct loopback origins, one shared catalog and lazily generated pages."""

    def __init__(self):
        self.catalog = json.dumps([f'Table{i:05}' for i in range(COLLECTIONS)]).encode()
        self.requests = Counter()
        self.versions = set()
        self.ready = asyncio.Event()
        self.active = self.peak = 0
        self.pages = []

    async def handle(self, reader, writer):
        try:
            method, path, _ = (await reader.readline()).decode().split()
            self.requests[method, path] += 1
            headers = await reader.readuntil(b'\r\n\r\n')
            if method == 'GET' and path in (HEALTH, VERSION):
                # Keep both halves of the probe in flight long enough to expose fan-out.
                self.active += 1
                self.peak = max(self.peak, self.active)
                await asyncio.sleep(0.08)
                self.active -= 1
                if path == VERSION:
                    self.versions.add(writer.get_extra_info('sockname')[1])
                    if len(self.versions) == PROFILES:
                        self.ready.set()
                    body = b'{"version":"fixture"}'
                else:
                    body = b'"Healthy"'
            elif method == 'GET' and path == CATALOG:
                body = self.catalog
            elif method == 'GET' and path == '/api/v1/p2p/active-peers':
                body = b'[]'
            elif method == 'GET' and path == f'{CATALOG}?name={TABLE}':
                body = json.dumps([{'Name': TABLE, 'Fields': [{'Name': 'title', 'Kind': 11}]}]).encode()
            elif method == 'POST' and path == '/api/v1/graphql':
                length = parse_headers(io.BytesIO(headers))['Content-Length']
                request = await reader.readexactly(int(length))
                body = self.page(json.loads(request)['query'])
            else:
                writer.write(b'HTTP/1.0 404 Not Found\r\n\r\n')
                return
            writer.write(f'HTTP/1.0 200 OK\r\nContent-Length: {len(body)}\r\n\r\n'.encode())
            writer.write(body)
            await writer.drain()
        finally:
            writer.close()

    def page(self, query):
        args = re.search(rf'{TABLE}\s*\(([^)]*)\)', query)
        paging = dict(re.findall(r'\b(limit|offset)\s*:\s*(\d+)\b', args[1])) if args else {}
        if paging.get('limit') != '11' or 'offset' not in paging:
            raise ValueError(f'expected ten rows plus one lookahead and an offset: {query}')
        offset = int(paging['offset'])
        self.pages.append(offset)
        # All letters change between pages, even with terminal diff rendering.
        rows = [{'_docID': f'doc{i:07}', 'title': chr(65 + i // 10) * 8}
                for i in range(offset, offset + 11)]
        return json.dumps({'data': {TABLE: rows}}).encode()


async def interactive(command, options, fixture):
    master, slave = pty.openpty()
    termios.tcsetwinsize(slave, (44, 140))
    reader = asyncio.StreamReader()
    transport, _ = await asyncio.get_running_loop().connect_read_pipe(
        lambda: asyncio.StreamReaderProtocol(reader), os.fdopen(master, 'rb', buffering=0))

    async def expect(marker):
        try:
            await asyncio.wait_for(reader.readuntil(marker), timeout=5)
        except TimeoutError:
            raise SystemExit(f'No PTY render for {marker!r}; requests: {fixture.requests}')

    try:
        process = await asyncio.create_subprocess_exec(
            *command, stdin=slave, stdout=slave, start_new_session=True, **options)
        try:
            # Synchronize below the rows we navigate. Each j/k repaints the newly
            # highlighted name, so health updates cannot count as key responses.
            await expect(b'Table00010')
            os.write(master, b'2')
            samples = []
            for key, indexes in [(b'j', range(1, 11)), (b'k', range(9, -1, -1))]:
                for index in indexes:
                    start = time.monotonic()
                    os.write(master, key)
                    await expect(f'Table{index:05}'.encode())
                    samples.append((time.monotonic() - start) * 1000)
            for key, marker in [(b'v', b'A'), (b'n', b'B'), (b'n', b'C')]:
                os.write(master, key)
                await expect(marker * 8)
            try:
                await asyncio.wait_for(fixture.ready.wait(), timeout=5)
            except TimeoutError:
                raise SystemExit(f'Only {len(fixture.versions)}/{PROFILES} profiles probed; '
                                 f'requests: {fixture.requests}')
            status = Path(f'/proc/{process.pid}/status').read_text()
            peak_mib = int(re.search(r'VmHWM:\s+(\d+) kB', status)[1]) / 1024
            os.write(master, b'q')
            if await asyncio.wait_for(process.wait(), timeout=5):
                raise SystemExit('LazyDefra did not exit cleanly')
            return sorted(samples), peak_mib
        finally:
            if process.returncode is None:
                process.kill()
                await process.wait()
    finally:
        os.close(slave)
        transport.close()


def cli_peak(command, options):
    # Child-reported monotonic intervals avoid sampling gaps and exclude the TUI.
    result = subprocess.run(
        [*command, 'run', '--all', '--approve-writes', '--show-data', 'client', 'collection list'],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=10, **options)
    rows = [json.loads(line) for line in result.stdout.splitlines()]
    if result.returncode or len(rows) != PROFILES or any(row['status'] != 'ok' for row in rows):
        raise SystemExit(f'Incomplete CLI batch: {rows}')
    events = []
    for row in rows:
        start, end = map(int, row['data'].split())
        events.extend([(start, 1), (end, -1)])
    active = peak = 0
    for _, change in sorted(events):
        active += change
        peak = max(peak, active)
    return peak


async def check(binary, home):
    fixture = Fixture()
    client = home / 'defra'
    client.write_text('''#!/usr/bin/python3 -I
import time
start = time.monotonic_ns()
time.sleep(0.10)
print(start, time.monotonic_ns())
''')
    client.chmod(0o700)
    config = home / 'workspace.toml'
    command = [binary, '-c', config]
    options = dict(cwd=home, env={'HOME': str(home), 'TERM': 'xterm-256color', 'LANG': 'C.UTF-8'})
    # Propagate fixture failures, including malformed or unbounded page queries.
    async with asyncio.TaskGroup() as handlers, AsyncExitStack() as stack:
        def serve(reader, writer):
            handlers.create_task(fixture.handle(reader, writer))
        with config.open('w') as out:
            print(f'binary = {json.dumps(str(client))}\nrefresh_seconds = 3600', file=out)
            for i in range(PROFILES):
                server = await asyncio.start_server(serve, '127.0.0.1', 0)
                await stack.enter_async_context(server)
                port = server.sockets[0].getsockname()[1]
                print(f'[[nodes]]\nname = "node{i}"\nurl = "http://127.0.0.1:{port}"', file=out)
        samples, rss = await interactive(command, options, fixture)
        children = await asyncio.to_thread(cli_peak, command, options)

    # One startup probe per profile, one catalog and peer list, and at most
    # one schema read and GraphQL request per page. No timer ticks in this run.
    request_budget = 2 * PROFILES + 2 + 2 * len(OFFSETS)
    print(f'{PROFILES} profiles, {COLLECTIONS} collections, {len(samples)} keys, '
          f'page offsets {fixture.pages}')
    metrics = [
        ('key-to-render p95 (ms)', samples[math.ceil(0.95 * len(samples)) - 1], 125),
        ('key-to-render max (ms)', samples[-1], 500),
        ('peak TUI RSS (MiB)', rss, 100),
        ('HTTP requests', sum(fixture.requests.values()), request_budget),
        ('peak health/version requests', fixture.peak, 8),
        ('peak CLI children', children, 4),
    ]
    exceeded = []
    for name, value, budget in metrics:
        print(f'{name}: {value:.1f} (budget {budget})')
        if value > budget:
            exceeded.append(name)
    if fixture.pages != OFFSETS or any(fixture.requests['GET', path] != PROFILES
                                       for path in (HEALTH, VERSION)):
        raise SystemExit(f'Unexpected paging or probe counts: {fixture.requests}')
    if exceeded:
        raise SystemExit(f'Budget exceeded: {", ".join(exceeded)}; requests: {fixture.requests}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='lazydefra-perf-') as directory:
        asyncio.run(check(args.binary.resolve(), Path(directory).resolve()))
