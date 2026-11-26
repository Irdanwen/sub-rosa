#!/usr/bin/env python3
"""A third party's verifier of Sub Rosa provenance notes, version 1.

Written from ADR-0131 (docs/adr/0131-...md, its "Format, version 1" and the
second pass addendum) alone, as anyone could write it: no code of the app is
read or imported, and nothing but the Python standard library is used (the
Ed25519 verification is RFC 8032's, written out here, strict as the ADR
defines it). It is the reference the app's own verifier is held to: the
gate runs it over the whole corpus (src-tauri/src/code/provenance/corpus/)
and requires the same verdict and the same fault code for every note.

Usage (run with `python3 -I`):
  provenance_verify.py NOTE --trusted keys.json [--key BASE64]...
                       [--facts facts.json] [--commit OID]
  provenance_verify.py --repo DIR COMMIT --trusted keys.json [--key BASE64]...
  provenance_verify.py --corpus DIR      (every case of a corpus, against
                                          its index.json; exit 0 when all agree)

Prints one JSON line: {"verdict": "verified"|"verified_outside_jail"|
"refused", "code", "line", "why"}. Exit 0 verified, 4 verified outside the
jail, 1 refused, 2 usage.
"""

import base64
import hashlib
import json
import os
import re
import subprocess
import sys

# ---------------------------------------------------------------------------
# Ed25519, strict (RFC 8032, plus: the key's encoding canonical, the key and
# R not of small order, S under L, the cofactorless equation on R's bytes).
# ---------------------------------------------------------------------------

P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = (-121665 * pow(121666, P - 2, P)) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)


def _inv(x):
    return pow(x, P - 2, P)


def _add(a, b):
    x1, y1, z1, t1 = a
    x2, y2, z2, t2 = b
    aa = (y1 - x1) * (y2 - x2) % P
    bb = (y1 + x1) * (y2 + x2) % P
    cc = t1 * 2 * D * t2 % P
    dd = z1 * 2 * z2 % P
    e, f, g, h = bb - aa, dd - cc, dd + cc, bb + aa
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _mul(s, point):
    q = (0, 1, 1, 0)
    while s > 0:
        if s & 1:
            q = _add(q, point)
        point = _add(point, point)
        s >>= 1
    return q


def _equal(a, b):
    x1, y1, z1, _ = a
    x2, y2, z2, _ = b
    return (x1 * z2 - x2 * z1) % P == 0 and (y1 * z2 - y2 * z1) % P == 0


def _encode(point):
    x, y, z, _ = point
    zi = _inv(z)
    x, y = x * zi % P, y * zi % P
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


def _decode(raw, canonical):
    """The point `raw` encodes, or None. `canonical`: y under P, and no sign
    on a zero x (RFC 8032 5.1.3)."""
    if len(raw) != 32:
        return None
    n = int.from_bytes(raw, "little")
    sign = n >> 255
    y = n & ((1 << 255) - 1)
    if y >= P:
        if canonical:
            return None
        y %= P
    x2 = (y * y - 1) * _inv(D * y * y + 1) % P
    if x2 == 0:
        if sign and canonical:
            return None
        x = 0
    else:
        x = pow(x2, (P + 3) // 8, P)
        if (x * x - x2) % P != 0:
            x = x * SQRT_M1 % P
        if (x * x - x2) % P != 0:
            return None
        if (x & 1) != sign:
            x = P - x
    return (x, y, 1, x * y % P)


BASE = _decode((4 * _inv(5) % P).to_bytes(32, "little"), True)
IDENTITY = (0, 1, 1, 0)


def _small_order(point):
    return _equal(_mul(8, point), IDENTITY)


def ed25519_strict(public, signature, message):
    if len(public) != 32 or len(signature) != 64:
        return False
    a = _decode(public, True)
    if a is None or _small_order(a):
        return False
    r_bytes, s = signature[:32], int.from_bytes(signature[32:], "little")
    if s >= L:
        return False
    r = _decode(r_bytes, False)
    if r is None or _small_order(r):
        return False
    k = int.from_bytes(hashlib.sha512(r_bytes + public + message).digest(), "little") % L
    neg_a = ((P - a[0]) % P, a[1], a[2], (P - a[3]) % P)
    return _encode(_add(_mul(s, BASE), _mul(k, neg_a))) == r_bytes


# ---------------------------------------------------------------------------
# The canonical JSON (ADR-0131, "Encoding")
# ---------------------------------------------------------------------------

MAX = 2**53 - 1
KEY = re.compile(r"[a-z0-9_]+\Z")


class NotCanonical(Exception):
    pass


def _pairs(pairs):
    out = {}
    for k, v in pairs:
        if k in out:
            raise NotCanonical("a key twice")
        out[k] = v
    return out


def _no_float(_):
    raise NotCanonical("a number that is not an integer")


def enc_string(text):
    out = ['"']
    for ch in text:
        o = ord(ch)
        if 0xD800 <= o <= 0xDFFF:
            raise NotCanonical("a lone surrogate")
        out.append({'"': '\\"', "\\": "\\\\", "\b": "\\b", "\t": "\\t", "\n": "\\n", "\f": "\\f",
                    "\r": "\\r"}.get(ch, "\\u%04x" % o if o < 0x20 else ch))
    out.append('"')
    return "".join(out)


def enc(value):
    if value is None:
        return "null"
    if value is True:
        return "true"
    if value is False:
        return "false"
    if isinstance(value, int):
        if not -MAX <= value <= MAX:
            raise NotCanonical("an integer out of range")
        return str(value)
    if isinstance(value, str):
        return enc_string(value)
    if isinstance(value, list):
        return "[" + ",".join(enc(v) for v in value) + "]"
    if isinstance(value, dict):
        for k in value:
            if not KEY.match(k):
                raise NotCanonical("a key outside a-z, 0-9 and _")
        return "{" + ",".join(enc_string(k) + ":" + enc(value[k]) for k in sorted(value)) + "}"
    raise NotCanonical("not a JSON value")


def parse_canonical(text):
    try:
        value = json.loads(text, object_pairs_hook=_pairs, parse_float=_no_float, parse_constant=_no_float)
    except NotCanonical:
        raise
    except ValueError:
        raise NotCanonical("not JSON")
    if enc(value) != text:
        raise NotCanonical("not in canonical form")
    return value


# ---------------------------------------------------------------------------
# Forms
# ---------------------------------------------------------------------------

HEX64 = re.compile(r"[0-9a-f]{64}\Z")
OID = re.compile(r"(?:[0-9a-f]{40}|[0-9a-f]{64})\Z")
RUN = re.compile(r"[A-Za-z0-9_-]{1,64}\Z")
WORD = re.compile(r"[A-Za-z0-9._+:-]{1,100}\Z")
TEXT = re.compile(r"[\x20-\x7e]{1,200}\Z")
AT = re.compile(r"([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})\.[0-9]{3}Z\Z")
MODES = ("100644", "100755", "120000", "160000")
ATTESTATION = "inference only, by the operator; this device's signature covers the rest"
TYPES = ("run.started", "invocation", "run.status", "tool.call", "write", "approval", "permission",
         "model.usage", "completion", "error", "sandbox", "condensation", "checkpoint")
FORGETTABLE = ("tool.call", "model.usage", "error")


def is_str(v):
    return isinstance(v, str)


def is_int(v):
    return isinstance(v, int) and not isinstance(v, bool) and 0 <= v <= MAX


def is_bool(v):
    return isinstance(v, bool)


def is_hash(v):
    return is_str(v) and bool(HEX64.match(v))


def is_oid(v):
    return is_str(v) and bool(OID.match(v))


def is_word(v):
    return is_str(v) and bool(WORD.match(v))


def is_text(v):
    return is_str(v) and bool(TEXT.match(v))


def is_at(v):
    m = AT.match(v) if is_str(v) else None
    if not m or len(v) != 24:
        return False
    year, month, day, hour, minute, second = (int(g) for g in m.groups())
    leap = (year % 4 == 0 and year % 100 != 0) or year % 400 == 0
    days = {1: 31, 2: 29 if leap else 28, 3: 31, 4: 30, 5: 31, 6: 30, 7: 31, 8: 31, 9: 30, 10: 31, 11: 30,
            12: 31}.get(month)
    return bool(days) and 1 <= day <= days and hour <= 23 and minute <= 59 and second <= 59


def is_path(v):
    if not is_str(v) or v == "" or "\\" in v:
        return False
    if any(ord(c) < 0x20 or 0x7F <= ord(c) <= 0x9F for c in v):
        return False
    return all(seg not in ("", ".", "..") for seg in v.split("/"))


def or_null(test):
    return lambda v: v is None or test(v)


def one_of(*words):
    return lambda v: is_str(v) and v in words


def b64(text):
    try:
        raw = base64.b64decode(text, validate=True)
    except (ValueError, TypeError):
        return None
    return raw if base64.b64encode(raw).decode() == text else None


def file_ok(f):
    if not isinstance(f, dict) or set(f) != {"mode", "object_key", "path", "path_key", "state", "uncertain"}:
        return False
    p, k = f["path"], f["path_key"]
    if not ((is_str(p) and is_path(p) and k is None) or (p is None and is_hash(k))):
        return False
    if not is_bool(f["uncertain"]):
        return False
    if f["state"] == "present":
        return f["mode"] in MODES and is_hash(f["object_key"])
    if f["state"] in ("absent", "unknown"):
        return f["mode"] is None and f["object_key"] is None
    return False


def before_ok(f):
    if not isinstance(f, dict) or set(f) != {"mode", "oid", "path", "state"} or not is_path(f["path"]):
        return False
    if f["state"] == "present":
        return f["mode"] in MODES and is_oid(f["oid"])
    return f["state"] == "absent" and f["mode"] is None and f["oid"] is None


def opened_ok(f):
    return (isinstance(f, dict) and set(f) == {"path", "path_key", "salt", "seq"} and is_path(f["path"])
            and (f["path_key"] is None or is_hash(f["path_key"])) and (f["salt"] is None or is_hash(f["salt"]))
            and is_int(f["seq"]) and f["seq"] >= 1)


def listed(test):
    def check(v):
        if not isinstance(v, list) or not all(test(i) for i in v):
            return False
        paths = [i["path"] for i in v]
        return all(a < b for a, b in zip(paths, paths[1:]))
    return check


def receipt_ok(v):
    return (isinstance(v, dict) and set(v) == {"reason", "status"} and v["status"] == "absent"
            and is_text(v["reason"]))


def seqs_ok(v):
    return (isinstance(v, list) and len(v) > 0 and all(is_int(i) and i >= 1 for i in v)
            and all(a < b for a, b in zip(v, v[1:])))


def calls_ok(v):
    # A completion's tool calls (ADR-0143 addendum): each its tool, the
    # SHA-256 of its arguments and the keyed print of its id.
    return isinstance(v, list) and all(
        isinstance(c, dict) and set(c) == {"args", "call_key", "tool"} and is_hash(c["args"])
        and is_hash(c["call_key"]) and is_word(c["tool"]) for c in v)


WORD_N = or_null(is_word)
HASH_N = or_null(is_hash)
SCHEMA = {
    "run.started": {"attestation": lambda v: v == ATTESTATION, "engine": WORD_N, "mode": WORD_N,
                    "model": WORD_N, "source": WORD_N},
    "invocation": {"engine": WORD_N, "mode": WORD_N, "model": WORD_N, "resumed": is_bool,
                   "sandboxed": is_bool},
    "run.status": {"cost_incomplete": is_bool, "cost_micro_usd": or_null(is_int), "status": WORD_N,
                   "turns": is_int},
    "tool.call": {"call_key": HASH_N, "command_key": HASH_N, "kind": WORD_N, "ok": is_bool,
                  "path": or_null(is_path), "path_key": HASH_N, "query_key": HASH_N, "tool": WORD_N},
    "write": {"attribution": one_of("start", "tool", "background", "hand", "rewind"), "call_key": HASH_N,
              "files": lambda v: isinstance(v, list) and all(file_ok(f) for f in v), "step": is_int,
              "tool": WORD_N, "tree_key": is_hash},
    "approval": {"by": WORD_N, "command_key": HASH_N, "decision": WORD_N, "kind": WORD_N,
                 "phase": one_of("requested", "resolved"), "request_key": HASH_N, "rule_key": HASH_N},
    "permission": {"action": one_of("allow", "deny", "ask"), "by": or_null(one_of("policy", "classifier")),
                   "call_key": HASH_N, "judge": one_of("rules", "hooks", "engine"), "rule_key": HASH_N,
                   "tool": WORD_N, "trusted": or_null(is_bool)},
    # The auto mode's judge (judge "auto"): the fields of any permission line,
    # then what the judge said; never the action's text nor the context's.
    "permission.auto": {"action": one_of("allow", "deny", "ask"), "by": lambda v: v is None,
                        "call_key": HASH_N, "judge": one_of("auto"), "rule_key": HASH_N,
                        "tool": WORD_N, "trusted": or_null(is_bool), "reason": or_null(is_text),
                        "why": WORD_N, "cost_micro_usd": is_int, "estimated": is_bool,
                        "prompt_version": WORD_N,
                        "labels": lambda v: isinstance(v, list) and len(v) <= 32
                        and all(x in ("user", "repo", "web", "agent", "other") for x in v),
                        "findings": lambda v: isinstance(v, list) and len(v) <= 32
                        and all(is_word(x) for x in v)},
    "model.usage": {"cached_tokens": is_int, "cost_micro_usd": or_null(is_int), "estimated": is_bool,
                    "input_tokens": is_int, "model": WORD_N, "output_tokens": is_int, "receipt": receipt_ok,
                    "route_declared": WORD_N},
    "completion": {"answer": is_hash, "calls": calls_ok, "kind": one_of("main", "aux"), "n": is_int,
                   "turn": is_int},
    "error": {"code": WORD_N, "message_key": HASH_N, "recoverable": is_bool},
    "sandbox": {"sandboxed": is_bool},
    "condensation": {"forgotten": seqs_ok, "reason": is_text},
    "checkpoint": {"alg": one_of("ed25519"), "base": or_null(is_oid), "before_run": listed(before_ok),
                   "commit": or_null(is_oid), "head": is_hash, "key": is_str,
                   "kind": one_of("run_end", "commit"), "lost": is_int, "opened": listed(opened_ok),
                   "prefix": lambda v: v is None or v == "" or is_path(v), "signature": is_str,
                   "signed_seq": is_int},
}


class Refused(Exception):
    def __init__(self, code, line, why):
        super().__init__(why)
        self.code, self.line, self.why = code, line, why


def object_key(salt, mode, oid):
    return hashlib.sha256(("subrosa-provenance/1 object\n%s\n%s\n%s" % (salt, mode, oid)).encode()).hexdigest()


def verify(note_bytes, trusted, facts=None, attached=None):
    try:
        note = note_bytes.decode("utf-8")
    except UnicodeDecodeError:
        raise Refused("malformed", 0, "not UTF-8")
    header = "subrosa-provenance/1\n"
    if not note.startswith(header):
        raise Refused("malformed", 0, "not a provenance note of version 1")
    rest = note[len(header):]
    if rest == "":
        raise Refused("malformed", 1, "no line")
    if not rest.endswith("\n"):
        raise Refused("malformed", rest.count("\n") + 1, "the note is cut")
    texts = rest[:-1].split("\n")
    for i, t in enumerate(texts, 1):
        if t == "":
            raise Refused("malformed", i, "an empty line")
    prev, run, kinds, forgotten = "0" * 64, None, [], set()
    by_path, by_print = {}, {}
    last_cp, jail, source = None, None, None
    summary = {"engine": None, "mode": None, "models": set()}
    for i, text in enumerate(texts, 1):
        try:
            line = parse_canonical(text)
        except NotCanonical as e:
            raise Refused("malformed", i, str(e))
        if not isinstance(line, dict) or set(line) != {"at", "body", "prev", "run", "seq", "type", "v"}:
            raise Refused("malformed", i, "a line has exactly seven fields")
        if line["v"] != 1 or is_bool(line["v"]):
            raise Refused("malformed", i, "another version")
        if not is_int(line["seq"]) or line["seq"] < 1:
            raise Refused("malformed", i, "seq")
        if not isinstance(line["body"], dict):
            raise Refused("malformed", i, "body")
        if not is_hash(line["prev"]):
            raise Refused("malformed", i, "prev")
        if not is_at(line["at"]):
            raise Refused("malformed", i, "at")
        if not is_str(line["run"]) or not RUN.match(line["run"]):
            raise Refused("malformed", i, "run")
        if not is_str(line["type"]):
            raise Refused("malformed", i, "type")
        if run is None:
            run = line["run"]
        elif line["run"] != run:
            raise Refused("other_run", i, "another run")
        if line["seq"] != i:
            raise Refused("seq", i, "seq is not the line's place")
        if line["prev"] != prev:
            raise Refused("chain", i, "the chain")
        kind, body = line["type"], line["body"]
        if kind not in TYPES:
            raise Refused("type", i, "a type version 1 does not know")
        auto = kind == "permission" and isinstance(body, dict) and body.get("judge") == "auto"
        schema = SCHEMA["permission.auto" if auto else kind]
        if set(body) != set(schema):
            raise Refused("body", i, "other fields")
        for key in sorted(schema):
            if not schema[key](body[key]):
                raise Refused("body", i, "the form of " + key)
        if kind == "tool.call" and body["path"] is not None and body["path_key"] is not None:
            raise Refused("body", i, "a path and a print both")
        if kind == "write":
            for f in body["files"]:
                record = (f, i, line["seq"], body["attribution"] == "hand")
                if f["path"] is not None:
                    by_path[f["path"]] = record
                else:
                    by_print[f["path_key"]] = record
        elif kind == "sandbox":
            jail = (True if jail is None else jail) and body["sandboxed"]
        elif kind == "run.started":
            source = body["source"]
            summary["engine"], summary["mode"] = body["engine"], body["mode"]
        elif kind == "condensation":
            for s in body["forgotten"]:
                if s > len(kinds):
                    raise Refused("condensation", i, "forgets a line that does not come before it")
                if kinds[s - 1] not in FORGETTABLE:
                    raise Refused("condensation", i, "forgets a line never forgotten")
                if s in forgotten:
                    raise Refused("condensation", i, "forgets a line twice")
                forgotten.add(s)
        elif kind == "checkpoint":
            if body["signed_seq"] != i - 1 or body["head"] != prev:
                raise Refused("checkpoint", i, "does not sign the line before it")
            if i == 1:
                raise Refused("checkpoint", i, "signs nothing")
            if body["kind"] == "commit":
                if not is_oid(body["commit"]):
                    raise Refused("checkpoint", i, "names no commit")
                if not is_str(body["prefix"]):
                    raise Refused("checkpoint", i, "prefix")
            elif (body["commit"] is not None or body["base"] is not None or body["prefix"] is not None
                  or body["before_run"] != [] or body["opened"] != []):
                raise Refused("checkpoint", i, "a run's end names a commit")
            public = b64(body["key"])
            point = _decode(public, True) if public is not None and len(public) == 32 else None
            if point is None or _small_order(point):
                # Not a point, not its canonical encoding, or of small order: a key
                # version 1 refuses as a key (ADR-0131, third pass, N4).
                raise Refused("bad_key", i, "not an Ed25519 public key version 1 admits")
            signature = b64(body["signature"])
            if signature is None or len(signature) != 64:
                raise Refused("bad_signature", i, "not a signature")
            unsigned = {k: v for k, v in body.items() if k != "signature"}
            message = b"subrosa-provenance/1 checkpoint\n" + enc(
                {"body": unsigned, "run": line["run"], "seq": line["seq"], "v": 1}).encode()
            if not ed25519_strict(public, signature, message):
                raise Refused("bad_signature", i, "the signature does not match")
            if public not in trusted:
                raise Refused("untrusted_key", i, "a key not trusted")
            if body["lost"] > 0:
                raise Refused("incomplete", i, "lines were lost")
            last_cp = (i, line)
        kinds.append(kind)
        prev = hashlib.sha256(text.encode("utf-8")).hexdigest()
    if last_cp is None:
        raise Refused("unsigned", 0, "no checkpoint")
    if last_cp[0] != len(texts):
        raise Refused("unsigned", last_cp[0] + 1, "lines after the last checkpoint")
    cp_line, cp = last_cp[0], last_cp[1]["body"]
    if attached is not None and cp["commit"] != attached:
        raise Refused("commit", cp_line, "not the commit it is attached to")
    if cp["kind"] == "commit":
        compare(cp, cp_line, facts, by_path, by_print)
    return "verified" if jail is True else "verified_outside_jail"


def compare(cp, cp_line, facts, by_path, by_print):
    if facts is None:
        raise Refused("diff_not_compared", cp_line, "no diff")
    if facts["base"] != cp["base"] or facts["commit"] != cp["commit"]:
        raise Refused("commit", cp_line, "not the diff the checkpoint names")
    if facts["parent"] != cp["base"]:
        raise Refused("commit", cp_line, "the base is not the first parent")
    prefix = cp["prefix"]
    before = {e["path"]: e for e in cp["before_run"]}
    opened = {e["path"]: e for e in cp["opened"]}
    if set(before) & set(opened):
        raise Refused("before_run", cp_line, "both written and changed before")
    used = set()
    for change in facts["changes"]:
        path = change["path"]
        if prefix:
            if not path.startswith(prefix + "/") or path == prefix + "/":
                raise Refused("undeclared_change", cp_line, "outside the folder")
            rel = path[len(prefix) + 1:]
        else:
            rel = path
        after = change["after"]
        if rel in opened:
            used.add(rel)
            o = opened[rel]
            if o["path_key"] is None:
                rec = by_path.get(rel)
            elif rel in by_path:
                rec = None
            else:
                rec = by_print.get(o["path_key"])
            if rec is None:
                raise Refused("opened", cp_line, "opens a file the journal does not record")
            entry, line, seq, _hand = rec
            if o["seq"] != seq:
                raise Refused("opened", cp_line, "opens another state than the last")
            if entry["state"] == "unknown":
                raise Refused("undeclared_change", line, "an unknown state")
            if entry["state"] == "present":
                ok = (o["salt"] is not None and after is not None and entry["mode"] == after["mode"]
                      and entry["object_key"] == object_key(o["salt"], after["mode"], after["oid"]))
            else:
                ok = o["salt"] is None and after is None
            if not ok:
                raise Refused("undeclared_change", line, "not what the journal last recorded")
            continue
        if rel in before:
            used.add(rel)
            e = before[rel]
            state = {"mode": e["mode"], "oid": e["oid"]} if e["state"] == "present" else None
            if state != after:
                raise Refused("undeclared_change", cp_line, "not what it was before the run")
            continue
        if rel in by_path:
            raise Refused("opened", cp_line, "the journal's last state is not opened")
        raise Refused("undeclared_change", cp_line, "a change the journal does not declare")
    if set(before) - used:
        raise Refused("before_run", cp_line, "a before_run entry the diff does not change")
    if set(opened) - used:
        raise Refused("opened", cp_line, "opens a file the diff does not change")


# ---------------------------------------------------------------------------
# Inputs
# ---------------------------------------------------------------------------

def git(repo, *args):
    env = {"PATH": "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin", "GIT_TERMINAL_PROMPT": "0",
           "GIT_PAGER": "cat", "GIT_CONFIG_NOSYSTEM": "1", "HOME": os.environ.get("HOME", "/")}
    out = subprocess.run(["git", "-C", repo, *args], capture_output=True, stdin=subprocess.DEVNULL,
                         env=env, timeout=60)
    if out.returncode != 0:
        raise RuntimeError(out.stderr.decode("utf-8", "replace"))
    return out.stdout


def repo_facts(repo, commit, base):
    """The diff git computes from `base` to `commit`, and `commit`'s first
    parent. Names reach git only once the note passed without them, exact."""
    if not is_oid(commit) or (base is not None and not is_oid(base)):
        return None
    parents = git(repo, "rev-list", "--parents", "-n", "1", "--end-of-options", commit).decode().split()
    parent = parents[1] if len(parents) > 1 else None
    args = ["diff-tree", "-r", "-z", "--no-renames", "--no-ext-diff", "--raw"]
    args += ["--end-of-options", base, commit] if base else ["--root", "--end-of-options", commit]
    fields = [f for f in git(repo, *args).split(b"\0") if f]
    changes, i = [], 0
    while i < len(fields):
        meta = fields[i].decode()
        i += 1
        if not meta.startswith(":"):
            continue
        _, mode, _, oid, status = meta[1:].split(" ")
        path = fields[i].decode("utf-8")
        i += 1
        gone = status.startswith("D") or set(mode) == {"0"}
        changes.append({"path": path, "after": None if gone else {"mode": mode, "oid": oid}})
    return {"commit": commit, "base": base, "parent": parent, "changes": changes}


def trusted_keys(path, extra):
    keys = set()
    if path:
        with open(path, "rb") as f:
            for k in json.load(f).get("keys", []):
                raw = b64(k.get("public", ""))
                if raw and len(raw) == 32 and hashlib.sha256(raw).hexdigest() == k.get("fingerprint"):
                    keys.add(raw)
    for text in extra:
        raw = b64(text)
        if raw is None or len(raw) != 32:
            raise SystemExit("--key %r is not an Ed25519 public key in base64" % text)
        keys.add(raw)
    return keys


def verdict(note_bytes, trusted, facts=None, attached=None, repo=None):
    try:
        if repo is not None:
            # The note's shape, chain and signatures first, without the diff.
            try:
                verify(note_bytes, trusted, None, attached)
            except Refused as e:
                if e.code != "diff_not_compared":
                    raise
            last = parse_canonical(note_bytes.decode("utf-8").rstrip("\n").split("\n")[-1])["body"]
            facts = repo_facts(repo, last["commit"], last["base"])
        outcome = verify(note_bytes, trusted, facts, attached)
        return {"verdict": outcome}
    except Refused as e:
        return {"verdict": "refused", "code": e.code, "line": e.line, "why": e.why}


def run_corpus(directory):
    with open(os.path.join(directory, "index.json")) as f:
        cases = json.load(f)["cases"]
    trusted = trusted_keys(os.path.join(directory, "trusted.json"), [])
    diverge = []
    for case in cases:
        with open(os.path.join(directory, case["name"] + ".note"), "rb") as f:
            got = verdict(f.read(), trusted, case["facts"], case["commit"])
        want = ("refused:" + case["refused"]) if case["refused"] else case["outcome"]
        mine = ("refused:" + got["code"]) if got["verdict"] == "refused" else got["verdict"]
        if mine != want:
            diverge.append((case["name"], want, mine))
    for name, want, mine in diverge:
        print("DIVERGES %s: the app says %s, this verifier %s" % (name, want, mine))
    print(json.dumps({"cases": len(cases), "divergences": len(diverge)}))
    return 0 if not diverge and cases else 1


def main(argv):
    if "--corpus" in argv:
        return run_corpus(argv[argv.index("--corpus") + 1])
    keys, positional, opts, i = [], [], {}, 0
    while i < len(argv):
        a = argv[i]
        if a == "--key":
            keys.append(argv[i + 1])
            i += 2
        elif a in ("--trusted", "--facts", "--commit", "--repo"):
            opts[a] = argv[i + 1]
            i += 2
        elif a.startswith("-"):
            print(__doc__, file=sys.stderr)
            return 2
        else:
            positional.append(a)
            i += 1
    if len(positional) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    trusted = trusted_keys(opts.get("--trusted"), keys)
    if "--repo" in opts:
        commit = git(opts["--repo"], "rev-parse", "--verify", "--quiet", "--end-of-options",
                     positional[0] + "^{commit}").decode().strip()
        note = git(opts["--repo"], "notes", "--ref=subrosa-provenance", "show", "--end-of-options", commit)
        result = verdict(note, trusted, attached=commit, repo=opts["--repo"])
    else:
        facts = None
        if "--facts" in opts:
            with open(opts["--facts"]) as f:
                facts = json.load(f)
        with open(positional[0], "rb") as f:
            result = verdict(f.read(), trusted, facts, opts.get("--commit"))
    print(json.dumps(result))
    return {"verified": 0, "verified_outside_jail": 4}.get(result["verdict"], 1)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
