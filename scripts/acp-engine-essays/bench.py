#!/usr/bin/env python3
"""Lot C8.7's essays (written by its audit): an editor's side of the real
`subrosa-code acp`, against the played model
(`src-tauri/tests/fixtures/code_guard_backend.py`, scenario `cmds`), the
real runtime (`hermes acp`) under its real jail. Free:
no call leaves the machine (the backend is played), no keychain (the dev key
is a fake, given by SUBROSA_DEV_API_KEY to the facade only).

Every case lives under $ACP_ESSAYS_CACHE/<case> (data, folders, its
`.out`), default ~/Library/Caches/subrosa-acp-essays, with TMPDIR
$ACP_ESSAYS_TMP, default /tmp/srx/acp-essays/tmp. Processes are stopped only
by the exact pids this bench started (the facade), and what is left is
listed by a read-only `ps` filtered on the case's own folder.
"""
import base64
import json
import os
import queue
import shutil
import signal
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
BIN = os.environ.get("ACP_ESSAYS_BIN", os.path.join(REPO, "src-tauri", "target", "debug", "subrosa-code"))
BIN = os.path.abspath(BIN)
CACHE = os.environ.get("ACP_ESSAYS_CACHE", os.path.expanduser("~/Library/Caches/subrosa-acp-essays"))
TMP = os.environ.get("ACP_ESSAYS_TMP", "/tmp/srx/acp-essays/tmp")
DEV_RUNTIME = os.path.expanduser("~/Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")


def cmds(*steps):
    """The prompt that plays these tool calls, one per completion."""
    raw = base64.b64encode(json.dumps(list(steps)).encode()).decode().rstrip("=")
    return f"SCENARIO=cmds CMDS={raw}"


class Case:
    def __init__(self, name):
        self.name = name
        self.base = os.path.join(CACHE, name)
        shutil.rmtree(self.base, ignore_errors=True)
        self.data = os.path.join(self.base, "data")
        os.makedirs(self.data)
        os.symlink(DEV_RUNTIME, os.path.join(self.data, "hermes-runtime"))
        os.makedirs(TMP, exist_ok=True)
        self.log = os.path.join(self.base, "backend.log")
        self.out = open(os.path.join(CACHE, f"{name}.out"), "w", encoding="utf-8")
        self.checks = []

    def folder(self, name, files=None):
        path = os.path.join(self.base, name)
        os.makedirs(path, exist_ok=True)
        for rel, body in (files or {"calc.py": "def add(a, b):\n    return a - b\n"}).items():
            full = os.path.join(path, rel)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w", encoding="utf-8") as f:
                f.write(body)
        return os.path.realpath(path)

    def env(self, **extra):
        env = {
            "HOME": os.environ["HOME"], "USER": os.environ.get("USER", ""), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "TMPDIR": TMP, "SUBROSA_DEV_API_KEY": "cdm_" + "a0d17c87" * 4,
            "SUBROSA_JUNE_API_BIN": os.path.join(REPO, "src-tauri", "tests", "fixtures", "code_guard_backend.py"), "GUARD_BACKEND_LOG": self.log,
            "SUBROSA_ACP_KEEP_SESSION": "1", "LANG": "en_US.UTF-8",
        }
        env.update(extra)
        return env

    def trust(self, path, read_only=False):
        args = [BIN, "trust", path, "--data-dir", self.data]
        shown = json.loads(subprocess.run(args, capture_output=True, text=True, check=True,
                                          stdin=subprocess.DEVNULL, env=self.env(), timeout=60).stdout)
        extra = ["--read-only"] if read_only else []
        given = json.loads(subprocess.run(args + ["--fingerprint", shown["fingerprint"], *extra], capture_output=True,
                                          text=True, check=True, stdin=subprocess.DEVNULL, env=self.env(), timeout=60).stdout)
        return given

    def check(self, what, ok, detail=""):
        self.checks.append((what, bool(ok)))
        line = ("PASS " if ok else "FAIL ") + what + (f" :: {detail}" if detail else "")
        print(line, flush=True)
        self.out.write(line + "\n")
        self.out.flush()

    def note(self, text):
        print("NOTE " + text, flush=True)
        self.out.write("NOTE " + text + "\n")
        self.out.flush()

    def left(self):
        """Read-only: processes whose command line names this case's folder."""
        ps = subprocess.run(["/bin/ps", "-axwwo", "pid=,ppid=,pgid=,command="], capture_output=True, text=True).stdout
        return [l.strip() for l in ps.splitlines() if self.base in l and "bench.py" not in l and "/bin/ps" not in l]

    def finish(self):
        failed = [w for w, ok in self.checks if not ok]
        summary = {"case": self.name, "checks": len(self.checks), "failed": failed}
        self.out.write(json.dumps(summary) + "\n")
        self.out.close()
        print(json.dumps(summary), flush=True)
        return 0 if not failed else 1


class Engine:
    def __init__(self, case, env=None, args=None, model="fake-model", budget="0.5"):
        self.case = case
        argv = [BIN, "acp", "--model", model, "--budget", budget, "--data-dir", case.data] if args is None else [BIN, *args]
        self.stderr_path = os.path.join(case.base, f"engine-{int(time.time()*1000)}.stderr")
        self.proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=open(self.stderr_path, "w"), env=env or case.env(), start_new_session=True)
        self.inbox = queue.Queue()
        self.seen = []
        self.transcript = open(os.path.join(case.base, "transcript.jsonl"), "a", encoding="utf-8")
        self.next = 1
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for raw in self.proc.stdout:
            line = raw.decode("utf-8", "replace").rstrip("\n")
            self.transcript.write(json.dumps({"t": time.time(), "from": "engine", "line": line}) + "\n")
            self.transcript.flush()
            try:
                self.inbox.put(json.loads(line))
            except ValueError:
                self.inbox.put({"unparsable": line})
        self.inbox.put({"eof": True})

    def raw(self, data: bytes):
        self.transcript.write(json.dumps({"t": time.time(), "from": "editor", "raw": data.decode("utf-8", "replace")[:500]}) + "\n")
        self.proc.stdin.write(data)
        self.proc.stdin.flush()

    def send(self, message):
        message = dict(message, jsonrpc="2.0")
        self.raw((json.dumps(message) + "\n").encode())

    def request(self, method, params, rid=None):
        if rid is None:
            rid = self.next
            self.next += 1
        self.send({"id": rid, "method": method, "params": params})
        return rid

    def pump(self, until, timeout, on_permission=None):
        """Reads until `until(message)`; permissions go to `on_permission`
        (returns the result to answer, or None for no answer)."""
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                m = self.inbox.get(timeout=0.5)
            except queue.Empty:
                continue
            if m.get("eof"):
                self.seen.append(m)
                return m if until(m) else None
            self.seen.append(m)
            if m.get("method") == "session/request_permission" and on_permission is not None:
                answer = on_permission(m)
                if answer is not None:
                    self.send({"id": m["id"], "result": answer})
            if until(m):
                return m
        return None

    def answer(self, rid, timeout, on_permission=None):
        return self.pump(lambda m: m.get("id") == rid and "method" not in m, timeout, on_permission)

    def texts(self, session=None):
        out = []
        for m in self.seen:
            if m.get("method") == "session/update":
                p = m.get("params", {})
                u = p.get("update", {})
                if u.get("sessionUpdate") == "agent_message_chunk" and (session is None or p.get("sessionId") == session):
                    out.append(u.get("content", {}).get("text", ""))
        return "".join(out)

    def initialize(self):
        rid = self.request("initialize", {"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": True, "writeTextFile": True}, "terminal": True}})
        return self.answer(rid, 30)

    def new_session(self, cwd, timeout=120):
        rid = self.request("session/new", {"cwd": cwd, "mcpServers": []})
        return self.answer(rid, timeout)

    def prompt(self, session, text, timeout=180, on_permission=None):
        rid = self.request("session/prompt", {"sessionId": session, "prompt": [{"type": "text", "text": text}]})
        return self.answer(rid, timeout, on_permission)

    def close(self, wait=120):
        """Closes the editor's side, waits; past `wait`, SIGKILL to the exact
        facade pid this bench started (still that process), never more."""
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            return self.proc.wait(timeout=wait)
        except subprocess.TimeoutExpired:
            if self.proc.poll() is None:
                os.kill(self.proc.pid, signal.SIGKILL)
            return self.proc.wait()

    def sessions_pids(self):
        """Read-only: the facade's children (`__acp-session`), by ppid."""
        ps = subprocess.run(["/bin/ps", "-axwwo", "pid=,ppid=,command="], capture_output=True, text=True).stdout
        out = []
        for l in ps.splitlines():
            parts = l.split(None, 2)
            if len(parts) == 3 and parts[1] == str(self.proc.pid) and "__acp-session" in parts[2]:
                out.append((int(parts[0]), parts[2]))
        return out


def allow(m):
    return {"outcome": {"outcome": "selected", "optionId": "allow_once"}}


def deny(m):
    return {"outcome": {"outcome": "selected", "optionId": "deny"}}
