#!/usr/bin/env python3
"""Stdio LSP latency probe. Run on the benchmark host, not during builds.
Usage: slang_bench.py PROJECT FILE -- SERVER [ARGS...]
Reports process-spawn → first diagnostics and sequential full-text edits (ms).
"""
import json
import pathlib
import queue
import subprocess
import sys
import threading
import time

project = pathlib.Path(sys.argv[1]).resolve()
source = project / sys.argv[2]
command = sys.argv[sys.argv.index('--') + 1:]
messages = queue.Queue()
start = time.monotonic()
p = subprocess.Popen(command, cwd=project, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                     stderr=subprocess.DEVNULL)


def reader():
    try:
        while True:
            headers = {}
            while True:
                line = p.stdout.readline()
                if not line:
                    raise EOFError('server exited')
                if line == b'\r\n':
                    break
                key, value = line.decode().split(':', 1)
                headers[key.lower()] = value.strip()
            messages.put(json.loads(p.stdout.read(int(headers['content-length']))))
    except Exception as e:
        messages.put(e)


def send(method, params, ident=None):
    msg = dict(jsonrpc='2.0', method=method, params=params)
    if ident is not None:
        msg['id'] = ident
    data = json.dumps(msg).encode()
    p.stdin.write(f'Content-Length: {len(data)}\r\n\r\n'.encode() + data)
    p.stdin.flush()


def wait(predicate):
    deadline = time.monotonic() + 60
    while True:
        msg = messages.get(timeout=max(.001, deadline - time.monotonic()))
        if isinstance(msg, Exception):
            raise msg
        if 'method' in msg and 'id' in msg:
            result = [] if msg['method'] == 'workspace/configuration' else None
            data = json.dumps(dict(jsonrpc='2.0', id=msg['id'], result=result)).encode()
            p.stdin.write(f'Content-Length: {len(data)}\r\n\r\n'.encode() + data)
            p.stdin.flush()
        if predicate(msg):
            return msg


threading.Thread(target=reader, daemon=True).start()
uri = source.as_uri()
text = source.read_text()
try:
    send('initialize', dict(processId=None, rootUri=project.as_uri(),
         workspaceFolders=[dict(uri=project.as_uri(), name=project.name)],
         capabilities={'textDocument': {'publishDiagnostics': {'versionSupport': True}}}), 1)
    initialized = wait(lambda m: m.get('id') == 1)
    send('initialized', {})
    send('textDocument/didOpen', {'textDocument': dict(uri=uri, languageId='systemverilog', version=1, text=text)})
    def diagnostics(m):
        return m.get('method') == 'textDocument/publishDiagnostics' and m['params']['uri'] == uri
    first = wait(diagnostics)
    startup = (time.monotonic() - start) * 1000
    edits = []
    # Add a unique syntax error, then remove it; require diagnostic contents to change.
    previous = first['params']['diagnostics']
    counts = [len(previous)]
    for version in range(2, 12):
        changed = text + ('\nmodule ;\n' if version % 2 == 0 else '\n')
        t = time.monotonic()
        send('textDocument/didChange', {'textDocument': dict(uri=uri, version=version),
                                      'contentChanges': [{'text': changed}]})
        msg = wait(lambda m: diagnostics(m) and m['params']['diagnostics'] != previous
                   and m['params'].get('version', version) == version)
        edits.append(round((time.monotonic() - t) * 1000, 2))
        previous = msg['params']['diagnostics']
        counts.append(len(previous))
    print(json.dumps(dict(project=project.name, startup_ms=round(startup, 2),
                          edits_ms=edits, diagnostic_counts=counts)))
    send('shutdown', None, 2)
    wait(lambda m: m.get('id') == 2)
    send('exit', None)
    p.stdin.close()
    p.wait(timeout=10)
finally:
    if p.poll() is None:
        p.terminate()
        p.wait(timeout=10)
