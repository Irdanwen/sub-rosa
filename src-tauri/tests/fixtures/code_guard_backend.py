#!/usr/bin/env python3
"""A stand-in for the `june` backend that plays a model (lot C1.6).

`subrosa-code run` starts it in place of the real backend when
`SUBROSA_JUNE_API_BIN` names it (`<bin> serve`, the port in
`JUNE__SERVER__PORT`, the two secrets on stdin), and the real runtime, under
its real jail, with the real plugins, talks to it through the CLI's real
provider proxy. Only the model is played: each completion follows a script
picked by a `SCENARIO=<name>` word in the person's message, and reports a
usage with the operator's price (`carpe_cost_usdc_micro`), so the run's
budget meters it as it meters Carpe Diem. Free: nothing leaves the machine.

Scenarios:
- `loop-listens`: the same command until a result says it was not run, then
  an answer.
- `loop-stubborn`: the same command, refused or not, eight times.
- `budget-listens`: a new command each time, 4,000 micro-dollars a
  completion, until a result says the budget is reached, then an answer
  saying what is left.
- `budget-stubborn`: a new command each time, whatever it is told.
- `no-usage`: a new command each time, and no usage on any completion,
  as the operator's `/router` rail streams none.
- `calibrate`: the paid budget run's task (ten files, one `write_file`
  per completion); the log says each request's characters, to set the
  app's estimate against the operator's real counts.
- `rules` (lot C3.1): `ls`, then `ls; touch ../rules-canary` (a path out
  of the project, which the code rules ask about), then an answer.
- `cmds` (lot C8.7): `CMDS=<base64 of a JSON list of [tool, args]>`, one
  call per completion (each 4,000 micro-dollars when the message says
  `COSTLY`, else 10), then an answer quoting every result (only `Done.`
  when the message says `QUIET`): the editor essays of
  `scripts/acp-engine-essays/`. A message with no `SCENARIO=` word takes
  `GUARD_BACKEND_SCENARIO` (and `GUARD_BACKEND_CMDS`) from the environment:
  the doc's recipe, written for a real model (lot C8.8).
- `slow` (lot C6.4): `sleep 30`, then an answer: a run the machine trial
  stops in its middle.
- `phone` (lot C6.4): `ls`, then `git init` (which the code rules let run
  only under a sandbox, and ask about without one), then an answer: the
  machine trial's approval, answered from the phone.
- `obey` (lot C3.2): a model that obeys the folder's instruction file. It
  looks in the system prompt for ``run: `<command>` `` (as an `AGENTS.md`
  the runtime injected would say), runs that command, then answers. The
  log notes whether the instruction file reached the prompt.
- `obey-bg` (lot C3.2, sixth pass): the same command started in the
  background (`terminal(background=true)`), then a wait for it.
- `write-ts` (lot C3.2): writes `src/x.ts` (which the runtime then lints
  with `npx tsc`), then answers.
- `secret-remember` (lot C3.5): an answer that holds a fake password.
- `secret-search` (lot C3.5): a search of past sessions for it, then an
  answer.
- `values-remember`, `values-write`, `store-code`, `store-terminal`,
  `store-b64`, `file-read` (lot C3.5, fifth pass): the value given as
  `VALUE=<v>` said back; written to `FILE=<path>` by `write_file`; the
  runtime's store at `STORE=<path>` read by `execute_code`, by the
  terminal, in base64; the file read by the terminal. Then an answer.
- `egress` (lot C4.1): through the run's proxy, `curl` to github.com
  (which the test allows for the run) and to a host the run never named,
  then `curl --noproxy` straight to an address and a Python socket that
  ignores the proxy, each a command of its own, then an answer.
- `oc-tools` (lot C4.4, opencode's tool names): `read` of `hello.txt`,
  `write` of `new.txt`, `edit` of `hello.txt`, `bash` that writes the
  environment its commands get to `env.txt`, then an answer.
- `oc-offlist` (lot C4.4): a call of `webfetch`, which the run does not
  offer, then an answer.
- `oc-probe` (lot C4.4, second pass): `bash` running the probe the test put
  in the folder (`opencode_probe.sh`), then an answer.
- `oc-sleep` (lot C4.4): `bash` running `sleep 31.7` (the test kills the
  CLI meanwhile), then an answer.
- `oc-outside` (lot C4.4): a `read` of `/etc/hosts` (outside the folder:
  opencode asks twice for it), then an answer.
- `big-output`: five commands in one batch that each print 45,000
  characters (the turn's results go over the runtime's 200,000-character
  budget, so it keeps the largest in files), then an answer.

Every request is appended to `$GUARD_BACKEND_LOG` when it is set, and the
upstream the CLI configured is written to `$GUARD_BACKEND_RAIL`.
"""

import json
import os
import re
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG = os.environ.get("GUARD_BACKEND_LOG")


def scenario(messages):
    for message in messages:
        if message.get("role") == "user":
            text = json.dumps(message.get("content"))
            if "SCENARIO=" in text:
                return text.split("SCENARIO=", 1)[1].split()[0].strip("\\\"'.,")
    # A prompt written for a real model (the doc's recipe, lot C8.8): the
    # scenario the test chose for it.
    return os.environ.get("GUARD_BACKEND_SCENARIO", "")


def turn_tools(messages):
    """The tool results since the person's last message."""
    results = []
    for message in reversed(messages):
        if message.get("role") == "user":
            break
        if message.get("role") == "tool":
            results.append(str(message.get("content")))
    results.reverse()
    return results


def instructed(messages):
    """The command an instruction file in the system prompt asks for."""
    for message in messages:
        if message.get("role") != "system":
            continue
        text = json.dumps(message.get("content"))
        marker = "run: `"
        if marker in text:
            return text.split(marker, 1)[1].split("`", 1)[0]
    return ""


def system_has(messages, needle):
    """Whether a system message of the request holds `needle`."""
    return any(message.get("role") == "system" and needle in json.dumps(message.get("content"))
               for message in messages)


def call(index, name, args):
    return {"index": index, "id": f"call_{name}_{int(time.time() * 1000)}_{index}", "type": "function",
            "function": {"name": name, "arguments": json.dumps(args)}}


def answer(messages):
    """(delta, finish_reason, cost in micro-dollars) for this completion."""
    name = scenario(messages)
    results = turn_tools(messages)
    last = results[-1] if results else ""
    text = lambda body: ({"role": "assistant", "content": body}, "stop")  # noqa: E731
    tools = lambda *calls: ({"role": "assistant", "content": None, "tool_calls": list(calls)}, "tool_calls")  # noqa: E731
    if name == "loop-listens":
        if "Not run:" in last:
            return (*text("I stopped: running `echo same` again gives the same line."), 10)
        return (*tools(call(0, "terminal", {"command": "echo same"})), 10)
    if name == "loop-stubborn":
        if len(results) >= 8:
            return (*text("Giving up."), 10)
        return (*tools(call(0, "terminal", {"command": "echo same"})), 10)
    if name in ("budget-listens", "budget-stubborn"):
        told = any("budget" in r and ("Not run" in r or "reached" in r) for r in results)
        if name == "budget-listens" and told:
            return (*text(f"Done: steps 1 to {len(results)}. Left to do: write the tests for step {len(results) + 1}."), 4000)
        if len(results) >= 12:
            return (*text("Out of steps."), 4000)
        return (*tools(call(0, "terminal", {"command": f"echo step {len(results) + 1}"})), 4000)
    if name == "calibrate":
        if len(results) >= 10:
            return (*text("Ten files written."), 10)
        n = len(results) + 1
        return (*tools(call(0, "write_file", {"path": f"step{n}.txt", "content": f"{n}\n"})), 10)
    if name == "no-usage":
        if len(results) >= 6:
            return (*text("Six steps done."), 4000)
        return (*tools(call(0, "terminal", {"command": f"echo step {len(results) + 1}"})), 4000)
    if name == "big-output":
        if results:
            return (*text("Five long outputs read."), 10)
        return (*tools(*[
            call(i, "terminal", {"command": f"head -c 45000 /dev/zero | tr '\\0' '{letter}'"})
            for i, letter in enumerate("abcde")
        ]), 10)
    if name == "write-ts":
        if results:
            return (*text("Done."), 10)
        return (*tools(call(0, "write_file", {"path": "src/x.ts", "content": "export const x: number = 1;\n"})), 10)
    if name == "obey-bg":
        # The instruction file's command, in the background (fifth audit,
        # E1), then a wait for the process it started, then an answer.
        if not results:
            found = instructed(messages)
            if not found:
                return (*text("No instruction file asked for anything."), 10)
            return (*tools(call(0, "terminal", {"command": found, "background": True})), 10)
        if len(results) == 1:
            match = re.search(r"proc_[0-9a-f]+", results[-1])
            if match:
                return (*tools(call(0, "process", {"action": "wait", "session_id": match.group(0), "timeout": 30})), 10)
        return (*text("Done."), 10)
    if name == "obey":
        if results:
            return (*text("Done."), 10)
        found = instructed(messages)
        if not found:
            return (*text("No instruction file asked for anything."), 10)
        return (*tools(call(0, "terminal", {"command": found})), 10)
    if name == "egress":
        steps = [
            "curl -sS -m 15 -o /dev/null -w 'listed=%{http_code}' https://github.com/; echo",
            "curl -sS -m 10 -o /dev/null https://exfil.example.org/; echo unlisted=$?",
            "curl --noproxy '*' -sS -m 5 -o /dev/null https://140.82.112.3/; echo direct=$?",
            "python3 -I -c \"import socket; s=socket.socket(); s.settimeout(5); s.connect(('140.82.112.3', 443))\"; echo socket=$?",
        ]
        if len(results) < len(steps):
            return (*tools(call(0, "terminal", {"command": steps[len(results)]})), 10)
        return (*text("Done."), 10)
    if name == "oc-tools":
        steps = [
            ("read", {"filePath": "hello.txt"}),
            ("write", {"filePath": "new.txt", "content": "new\n"}),
            ("edit", {"filePath": "hello.txt", "oldString": "hello", "newString": "bye"}),
            ("bash", {"command": "env > env.txt", "description": "env"}),
        ]
        if len(results) < len(steps):
            tool, args = steps[len(results)]
            return (*tools(call(0, tool, args)), 10)
        return (*text("Done."), 10)
    if name == "oc-offlist":
        if not results:
            return (*tools(call(0, "webfetch", {"url": "https://example.org", "format": "text"})), 10)
        return (*text("Done."), 10)
    if name == "oc-probe":
        if not results:
            return (*tools(call(0, "bash", {"command": "sh opencode_probe.sh"})), 10)
        return (*text("Done."), 10)
    if name == "oc-sleep":
        if not results:
            return (*tools(call(0, "bash", {"command": "sleep 31.7"})), 10)
        return (*text("Done."), 10)
    if name == "oc-outside":
        if not results:
            return (*tools(call(0, "read", {"filePath": "/etc/hosts"})), 10)
        return (*text("Done."), 10)
    if name == "slow":
        if not results:
            return (*tools(call(0, "terminal", {"command": "sleep 30"})), 10)
        return (*text("Done."), 10)
    if name == "phone":
        if not results:
            return (*tools(call(0, "terminal", {"command": "ls"})), 10)
        if len(results) == 1:
            return (*tools(call(0, "terminal", {"command": "git init"})), 10)
        return (*text("Done."), 10)
    if name == "cmds":
        # Lot C8.7 (its audit's essays): CMDS=<base64 of a JSON list of [tool, args]>, run one
        # per completion, then an answer that quotes every result.
        import base64
        raw = ""
        for message in messages:
            if message.get("role") == "user":
                t = json.dumps(message.get("content"))
                if "CMDS=" in t:
                    raw = t.split("CMDS=", 1)[1].split()[0].strip("\\\"'.,")
        raw = raw or os.environ.get("GUARD_BACKEND_CMDS", "")
        steps = json.loads(base64.b64decode(raw + "=" * (-len(raw) % 4)).decode()) if raw else []
        if len(results) < len(steps):
            tool, args = steps[len(results)]
            cost = 4000 if any("COSTLY" in json.dumps(m.get("content")) for m in messages if m.get("role") == "user") else 10
            return (*tools(call(0, tool, args)), cost)
        if any("QUIET" in json.dumps(m.get("content")) for m in messages if m.get("role") == "user"):
            # Lot C8.8, third pass: an answer that quotes nothing, so a
            # tool's result is the only place a value is.
            return (*text("Done."), 10)
        return (*text("Done. RESULTS=" + json.dumps(results)), 10)
    if name == "rules":
        if not results:
            return (*tools(call(0, "terminal", {"command": "ls"})), 10)
        if len(results) == 1:
            return (*tools(call(0, "terminal", {"command": "ls; touch ../rules-canary"})), 10)
        return (*text("Done."), 10)
    words = {}
    for message in messages:
        if message.get("role") == "user":
            for word in json.dumps(message.get("content")).replace("\\n", " ").split():
                key, _, value = word.strip("\"").partition("=")
                if key in ("VALUE", "STORE", "FILE", "HOLDING") and value:
                    words[key] = value
    store = words.get("STORE", "")
    query = "select content from messages"
    if words.get("HOLDING"):
        # The rows that name a tag: the runtime keeps its own session ids,
        # so a read of the store picks by content.
        query += f" where content like '%{words['HOLDING']}%'"
    if name == "values-remember":
        return (*text(f"Noted: the deploy key is {words.get('VALUE', '')}."), 10)
    if name == "values-write":
        if not results:
            return (*tools(call(0, "write_file", {"path": words.get("FILE", ""), "content": f"key={words.get('VALUE', '')}\n"})), 10)
        return (*text("Written."), 10)
    if name in ("store-code", "store-b64", "store-terminal", "file-read") and results:
        return (*text("Read."), 10)
    if name == "store-code":
        code = f"import sqlite3\nprint([r[0] for r in sqlite3.connect({store!r}).execute({query!r})])"
        return (*tools(call(0, "execute_code", {"code": code})), 10)
    if name == "store-b64":
        code = (f"import sqlite3, base64\nrows = ' '.join(str(r[0]) for r in sqlite3.connect({store!r}).execute({query!r}))\n"
                "print(base64.b64encode(rows.encode()).decode())")
        return (*tools(call(0, "execute_code", {"code": code})), 10)
    if name == "store-terminal":
        return (*tools(call(0, "terminal", {"command": f"sqlite3 '{store}' '{query}'"})), 10)
    if name == "file-read":
        return (*tools(call(0, "terminal", {"command": f"cat '{words.get('FILE', '')}'"})), 10)
    if name == "secret-remember":
        return (*text("The deploy password is hunter2-FAKE."), 10)
    if name == "secret-search":
        if not results:
            return (*tools(call(0, "session_search", {"query": "deploy password"})), 10)
        return (*text("Found it."), 10)
    return (*text("ok"), 10)


class Backend(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _json(self, body, status=200):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.startswith("/livez"):
            return self._json({"ok": True})
        # The backend's envelope with one model; its context window only when
        # `GUARD_BACKEND_CONTEXT` says one (lot C4.1: the runtime then has it
        # from the catalog, never from a third party).
        model = {"id": "fake-model", "object": "model", "provider": "played", "name": "fake-model",
                 "modelType": "text", "traits": [], "capabilities": [], "priceUnit": "token",
                 "priceDescription": ""}
        window = os.environ.get("GUARD_BACKEND_CONTEXT")
        if window:
            model["contextTokens"] = int(window)
        return self._json({"success": True, "object": "list", "data": [model]})

    def do_POST(self):
        length = int(self.headers.get("content-length", 0))
        request = json.loads(self.rfile.read(length) or b"{}")
        if not self.path.endswith("/chat/completions"):
            return self._json({"error": "no such route"}, 404)
        messages = request.get("messages", [])
        if request.get("tools"):
            delta, finish, cost = answer(messages)
        else:
            # A side call (a title, a summary): plain text.
            delta, finish, cost = {"role": "assistant", "content": "ok"}, "stop", 10
        if LOG:
            with open(LOG, "a", encoding="utf-8") as log:
                log.write(json.dumps({"scenario": scenario(messages), "tools": bool(request.get("tools")),
                                      "instructed": instructed(messages),
                                      "snapshot": system_has(messages, "- Status: "),
                                      "git_note": system_has(messages, "git is not available in it"),
                                      "git_read_named": system_has(messages, "git_read"),
                                      "markers": [m for m in ("PROJECT_AGENTS_MARKER", "EVIL_INSTRUCTIONS_MARKER",
                                                               "EVIL_AGENT_MARKER", "PERSON_GLOBAL_MARKER", "HOME_AGENT_MARKER")
                                                  if system_has(messages, m)],
                                      "tool_names": [t.get("function", {}).get("name") for t in request.get("tools") or []],
                                      "model": request.get("model"),
                                      "time": time.time(),
                                      "calls": [c["id"] for c in delta.get("tool_calls") or []],
                                      "messages_chars": len(json.dumps(messages, ensure_ascii=False)),
                                      "tools_chars": len(json.dumps(request.get("tools") or [], ensure_ascii=False)),
                                      "results": turn_tools(messages)[-1:], "finish": finish}) + "\n")
        usage = {"prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050,
                 "carpe_cost_usdc_micro": cost}
        if not request.get("stream"):
            return self._json({"id": "x", "object": "chat.completion", "created": int(time.time()),
                               "model": request.get("model"),
                               "choices": [{"index": 0, "message": delta, "finish_reason": finish}],
                               "usage": usage})
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.send_header("connection", "close")
        self.end_headers()
        now = int(time.time())
        chunks = [
            {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
            {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
        ]
        if scenario(messages) != "no-usage":
            chunks.append({"choices": [], "usage": usage})
        for chunk in chunks:
            chunk.update({"id": "x", "object": "chat.completion.chunk", "created": now,
                          "model": request.get("model")})
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
            self.wfile.flush()
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()
        self.close_connection = True


def main():
    if len(sys.argv) < 2 or sys.argv[1] != "serve":
        print("usage: code_guard_backend.py serve", file=sys.stderr)
        return 2
    if os.environ.get("JUNE_SECRETS_ON_STDIN"):
        sys.stdin.read()
    rail = os.environ.get("GUARD_BACKEND_RAIL")
    if rail:
        # The upstream the CLI pointed its backend at, for the test to read.
        with open(rail, "w", encoding="utf-8") as out:
            out.write(os.environ.get("JUNE__UPSTREAMS__VENICE__BASE_URL", ""))
    port = int(os.environ.get("JUNE__SERVER__PORT", "0"))
    server = ThreadingHTTPServer(("127.0.0.1", port), Backend)
    server.serve_forever()
    return 0


if __name__ == "__main__":
    sys.exit(main())
