#!/usr/bin/env python3
"""The code wiki's gate (lot C8.3, ADR-0144): 60 questions on 3 repositories.

  python3 -I wiki_gate.py answer --repos DIR --out DIR [--model ID] [--questions FILE] [--map off|on|both]
  python3 -I wiki_gate.py judge  --out DIR --judge-model ID
  python3 -I wiki_gate.py report --out DIR

`answer` reads each repository into its wiki and answers its questions
through `subrosa-code wiki ask` (the real path: the Rust wiki, the model in
Carpe Diem's TEE), with the repository map off, on, or both. The wiki is
sealed with a key of the process alone (SUBROSA_CODE_WIKI_EPHEMERAL=1), in a
data folder of the run's own: nothing reaches the person's keychain or data.

`judge` asks a model of another family than the one that answered whether
each answer gives the expected answer, strictly: JSON {"verdict": "right" or
"wrong", "why": "..."}. A reply off that shape is a "wrong" with its reason
(never silently right). `report` writes the rates.

The key is SUBROSA_DEV_API_KEY (from the caller's environment, never
printed); the binary is SUBROSA_CODE_BIN.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
QUESTIONS = HERE / "wiki" / "questions.jsonl"
BASE = os.environ.get("CARPE_DIEM_BASE_URL", "https://carpe-diem.xyz/api/operator").rstrip("/")

JUDGE_SYSTEM = (
    "You grade answers about a code repository. You are given a question, the expected answer "
    "(written by someone who read the code, with the file that proves it) and the answer to grade. "
    "The answer is right when it states the essential facts of the expected answer and contradicts "
    "none of them; extra correct detail is fine, and wording does not matter. It is wrong when it "
    "misses an essential fact, contradicts one, or says it cannot find the answer. Reply with JSON "
    'only, exactly {"verdict": "right" or "wrong", "why": "<one sentence>"}.'
)


def lines(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def answer(args: argparse.Namespace) -> int:
    binary = os.environ.get("SUBROSA_CODE_BIN")
    if not binary or not Path(binary).exists():
        raise SystemExit("SUBROSA_CODE_BIN names no binary")
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    questions = lines(Path(args.questions))
    by_repo: dict[str, list[dict]] = {}
    for q in questions:
        by_repo.setdefault(q["repo"], []).append(q)
    env = dict(os.environ, SUBROSA_CODE_WIKI_EPHEMERAL="1")
    code = 0
    for repo, items in by_repo.items():
        if args.only and repo not in args.only:
            continue
        source = Path(args.repos) / repo
        qfile = out / f"questions-{repo}.jsonl"
        qfile.write_text("".join(json.dumps(q) + "\n" for q in items))
        data = out / f"data-{repo}"
        data.mkdir(exist_ok=True)
        command = [
            binary, "wiki", "ask", "--dir", str(source), "--data-dir", str(data),
            "--questions", str(qfile), "--out", str(out / f"answers-{repo}.jsonl"),
            "--map", args.map,
        ]
        if not args.no_read:
            command.append("--read")
        if args.model:
            command += ["--model", args.model]
        started = time.time()
        with (out / f"stderr-{repo}.log").open("w") as err:
            done = subprocess.run(command, env=env, stdin=subprocess.DEVNULL, stdout=err, stderr=err, timeout=2400)
        print(f"{repo}: exit {done.returncode} in {time.time() - started:.0f} s", flush=True)
        code = code or done.returncode
    return code


def chat(model: str, system: str, user: str) -> tuple[str, float]:
    """One completion on `/v1`, through curl (the system's certificates, and
    the key read by curl from its standard input, never on a command line)."""
    key = os.environ.get("SUBROSA_DEV_API_KEY", "")
    if not key.startswith("cdm_"):
        raise SystemExit("no key")
    body = json.dumps({
        "model": model,
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        "temperature": 0,
        "max_tokens": 800,
        "reasoning_effort": "low",
        "stream": False,
    })
    config = (
        f'header = "Authorization: Bearer {key}"\n'
        'header = "Content-Type: application/json"\n'
        f'url = "{BASE}/v1/chat/completions"\n'
        'data = "@-"\n'
    )
    last = "no attempt"
    for attempt in range(3):
        # The config names the body as standard input's: curl reads the
        # config from a file descriptor of its own (3), the body from stdin.
        read, write = os.pipe()
        os.write(write, config.encode())
        os.close(write)
        try:
            done = subprocess.run(
                ["curl", "-sS", "--max-time", "120", "-D", "-", "-K", f"/dev/fd/{read}"],
                input=body, capture_output=True, text=True, timeout=150, pass_fds=(read,),
            )
        finally:
            os.close(read)
        if done.returncode == 0:
            # Text mode reads `\r\n` as `\n`: the head ends at a blank line.
            head, _, payload = done.stdout.partition("\n\n")
            while payload.startswith("HTTP/"):
                head, _, payload = payload.partition("\n\n")
            cost = 0.0
            for line in head.splitlines():
                if line.lower().startswith("x-carpe-cost-usdc-micro:"):
                    cost = float(line.split(":", 1)[1].strip() or 0) / 1e6
            try:
                value = json.loads(payload)
                return value["choices"][0]["message"]["content"] or "", cost
            except (ValueError, KeyError, IndexError, TypeError):
                last = f"unreadable reply ({payload[:80]!r})"
        else:
            last = f"curl {done.returncode}"
        time.sleep(2 * (attempt + 1))
    return f"(no reply: {last})", 0.0


def verdict_of(text: str) -> tuple[str, str]:
    body = text.strip()
    # A fenced reply is read inside its fence; anything else off the shape
    # is a wrong answer with its reason, never a right one.
    if body.startswith("```") and body.endswith("```"):
        body = body.strip("`").removeprefix("json").strip()
    try:
        value = json.loads(body)
    except ValueError:
        return "wrong", f"unreadable judge reply: {text[:120]!r}"
    if not isinstance(value, dict) or set(value) != {"verdict", "why"} or value["verdict"] not in ("right", "wrong"):
        return "wrong", f"judge reply off its shape: {text[:120]!r}"
    return value["verdict"], str(value["why"])


def judge(args: argparse.Namespace) -> int:
    out = Path(args.out)
    judged = out / f"judged-{args.judge_model}.jsonl"
    seen = {(j["id"], j["map"]) for j in lines(judged)} if judged.exists() else set()
    spent = 0.0
    with judged.open("a") as sink:
        for path in sorted(out.glob("answers-*.jsonl")):
            for row in lines(path):
                if (row["id"], row.get("map", False)) in seen:
                    continue
                given = (row.get("answer") or {}).get("answer") or f"(no answer: {row.get('error')})"
                user = (
                    f"Question: {row['question']}\n\nExpected answer: {row['expected']}\n"
                    f"(proved by {row['proof']})\n\nAnswer to grade:\n{given}"
                )
                text, cost = chat(args.judge_model, JUDGE_SYSTEM, user)
                spent += cost
                verdict, why = verdict_of(text)
                sink.write(json.dumps({
                    "id": row["id"], "repo": row["repo"], "map": row.get("map", False),
                    "verdict": verdict, "why": why, "judge": args.judge_model, "cost_usd": cost,
                }) + "\n")
                sink.flush()
    print(f"judged, ${spent:.4f}")
    return 0


def report(args: argparse.Namespace) -> int:
    out = Path(args.out)
    summary: dict = {}
    for judged in sorted(out.glob("judged-*.jsonl")):
        rows = lines(judged)
        for setting in sorted({r["map"] for r in rows}):
            chosen = [r for r in rows if r["map"] == setting]
            right = sum(r["verdict"] == "right" for r in chosen)
            per_repo = {}
            for repo in sorted({r["repo"] for r in chosen}):
                mine = [r for r in chosen if r["repo"] == repo]
                per_repo[repo] = f"{sum(r['verdict'] == 'right' for r in mine)}/{len(mine)}"
            summary[f"{judged.stem}|map={setting}"] = {
                "right": right, "total": len(chosen),
                "rate": round(right / len(chosen), 4) if chosen else None,
                "per_repo": per_repo,
            }
    costs = {"answers_usd": 0.0}
    for path in out.glob("answers-*.jsonl"):
        for row in lines(path):
            costs["answers_usd"] += (row.get("answer") or {}).get("cost_usd") or 0.0
    summary["costs"] = costs
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="step", required=True)
    a = sub.add_parser("answer")
    a.add_argument("--repos", required=True)
    a.add_argument("--out", required=True)
    a.add_argument("--model")
    a.add_argument("--questions", default=str(QUESTIONS))
    a.add_argument("--map", default="both", choices=["off", "on", "both"])
    a.add_argument("--only", nargs="*")
    a.add_argument("--no-read", action="store_true")
    j = sub.add_parser("judge")
    j.add_argument("--out", required=True)
    j.add_argument("--judge-model", required=True)
    r = sub.add_parser("report")
    r.add_argument("--out", required=True)
    args = parser.parse_args()
    return {"answer": answer, "judge": judge, "report": report}[args.step](args)


if __name__ == "__main__":
    sys.exit(main())
