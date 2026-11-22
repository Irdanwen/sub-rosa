"""Item 5, on the real facade: lines that are not the protocol. Each line
must be answered (or, for a notification, ignored) without a crash; the
engine must go on, and end cleanly when the stream is cut mid-line."""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e06_malformed")
toy = c.folder("toy"); c.trust(toy)
e = Engine(c)
def last_reply(timeout=10):
    return e.pump(lambda m: "id" in m and "method" not in m, timeout)
def probe(name, raw, expect_reply=True):
    n = len(e.seen)
    e.raw(raw if isinstance(raw, bytes) else raw.encode())
    r = last_reply(5 if expect_reply else 2)
    alive = e.proc.poll() is None
    c.note(f"{name}: {json.dumps(r)[:220]} alive={alive}")
    return r, alive
r, _ = probe("before initialize", '{"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":"/x"}}\n')
c.check("a request before initialize is refused", r and r.get("error"))
e.initialize()
cases = [
    ("not JSON", b"{this is not json\n", -32700),
    ("invalid UTF-8", b'{"jsonrpc":"2.0","id":2,"method":"x","params":"\xff\xfe"}\n', -32700),
    ("NUL byte", b'{"jsonrpc":"2.0","id":3,"method":"x"}\x00\n', -32700),
    ("JSON but not an object", b"[1,2,3]\n", -32600),
    ("batch", b'[{"jsonrpc":"2.0","id":4,"method":"initialize"}]\n', -32600),
    ("no jsonrpc", b'{"id":5,"method":"initialize"}\n', -32600),
    ("unknown method", b'{"jsonrpc":"2.0","id":6,"method":"session/bogus","params":{}}\n', -32601),
    ("id object", b'{"jsonrpc":"2.0","id":{"a":1},"method":"session/bogus"}\n', None),
    ("id float", b'{"jsonrpc":"2.0","id":1.5,"method":"session/bogus"}\n', None),
    ("nested 100000", b'{"jsonrpc":"2.0","id":7,"method":"x","params":' + b"[" * 100000 + b"]" * 100000 + b"}\n", -32700),
    ("params not an object", b'{"jsonrpc":"2.0","id":8,"method":"session/new","params":5}\n', -32602),
    ("cwd not a string", b'{"jsonrpc":"2.0","id":9,"method":"session/new","params":{"cwd":["/"]}}\n', -32602),
    ("prompt unknown session", b'{"jsonrpc":"2.0","id":10,"method":"session/prompt","params":{"sessionId":"ffffffffffffffffffffffffffffffff","prompt":[]}}\n', -32602),
    ("cancel as a request", b'{"jsonrpc":"2.0","id":11,"method":"session/cancel","params":{"sessionId":"x"}}\n', -32601),
    ("response with an unknown id", b'{"jsonrpc":"2.0","id":999,"result":{}}\n', None),
    ("response with a string id", b'{"jsonrpc":"2.0","id":"x","result":{}}\n', None),
]
for name, raw, code in cases:
    r, alive = probe(name, raw, expect_reply=code is not None)
    c.check(f"{name}: engine alive", alive)
    if code is not None:
        c.check(f"{name}: answered {code}", r and r.get("error", {}).get("code") == code, json.dumps(r)[:200])
for name, raw in [("notification, unknown", b'{"jsonrpc":"2.0","method":"session/bogus"}\n'),
                  ("prompt as a notification", b'{"jsonrpc":"2.0","method":"session/prompt","params":{"sessionId":"x","prompt":[]}}\n')]:
    r, alive = probe(name, raw, expect_reply=False)
    c.check(f"{name}: no answer, alive", r is None and alive, json.dumps(r))
# A line past 8 MiB, then a good line.
big = b'{"jsonrpc":"2.0","id":12,"method":"x","params":"' + b"a" * (9 * 1024 * 1024) + b'"}\n'
t = time.time()
r, alive = probe("9 MiB line", big)
c.check("9 MiB line: refused, alive", alive and r and r.get("error"), json.dumps(r)[:200])
c.note(f"9 MiB line took {time.time()-t:.1f}s")
rid = e.request("session/bogus", {})
r = e.answer(rid, 5)
c.check("the engine goes on after it", r and r["error"]["code"] == -32601)
# A session, then lines that name it badly.
s = e.new_session(toy)["result"]["sessionId"]
for name, params in [("prompt not a list", {"sessionId": s, "prompt": "text"}),
                     ("prompt missing", {"sessionId": s}),
                     ("session id not a string", {"sessionId": 5, "prompt": []})]:
    rid = e.request("session/prompt", params)
    r = e.answer(rid, 10)
    c.check(f"{name}: refused", r and r.get("error"), json.dumps(r)[:200])
r = e.prompt(s, cmds(["terminal", {"command": "echo still-fine"}]), on_permission=allow)
c.check("the session still works", "still-fine" in e.texts(s))
# Cut mid-line, then the end of the stream.
e.raw(b'{"jsonrpc":"2.0","id":13,"method":"sess')
t = time.time()
code = e.close(wait=120)
c.check("cut mid-line: engine exits 0", code == 0, str(code))
c.note(f"ended {time.time()-t:.1f}s after the cut")
err = open(e.stderr_path).read()
c.check("no panic in the engine's stderr", "panicked" not in err, err[-300:])
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
