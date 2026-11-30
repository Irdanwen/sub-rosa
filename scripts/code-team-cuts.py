#!/usr/bin/env python3
"""The bench of cuts of the team's loop (C7.5): kill the loop's worker with SIGKILL at the points of
`orchestrator/cuts.rs` and at random instants, restart it (the sweep a launch makes), and verify the ledger
after EVERY death (invariants I1 to I12, see cuts.rs). Exact pids only, never a pattern. Pays for nothing.

usage (cwd = src-tauri, after `cargo test --features code-cli --lib --no-run`):
    python3 -I scripts/code-team-cuts.py EXE points|newpoints|chain|random:N
EXE is the test binary of the lib. `points` is 36 scenarios (18 points, the first and second pass), `newpoints`
the six of the second pass (A1, C5), `chain` 24 chains of deaths, `random:N` N deaths at random instants; the 78 scenarios of the audit are
points (36) + newpoints (6) + chain (24) + random:12.
A violation is a line `VIOLATION ...` in the result of a scenario; the exit code is 1 if any scenario has one."""
import json, os, random, signal, subprocess, sys, tempfile, time, shutil

EXE = sys.argv[1]
WHICH = sys.argv[2] if len(sys.argv) > 2 else "points"
BASE = tempfile.mkdtemp(prefix="subrosa-cuts.", dir=os.environ.get("TMPDIR", "/tmp"))
ENV0 = dict(os.environ)
ENV0.pop("SUBROSA_DEV_API_KEY", None)

POINTS = ["after_intend", "after_intend_commit", "mid_intend_tx", "after_emit", "after_answer", "mid_answer_tx",
          "before_settle", "mid_lose_tx", "mid_lose_tx_after_spend", "seats_after_intend", "judge_in_flight",
          "seats_after_judge", "seats_between_answer_and_settle", "replan_after_create", "replan_after_fail", "finish_in_fx", "finish_after_fx",
          "decision_after_note"]

def run(role, d, kill_at=None, nth=1, kill_after=None, timeout=240):
    env = dict(ENV0, SUBROSA_CUT_DIR=d)
    if kill_at:
        env["SUBROSA_CUT_AT"] = kill_at; env["SUBROSA_CUT_NTH"] = str(nth)
    name = {"worker": "code::team::orchestrator::cuts::cuts_worker", "verify": "code::team::orchestrator::cuts::cuts_verify"}[role]
    p = subprocess.Popen([EXE, "--exact", name, "--ignored", "--nocapture", "--test-threads=1"], env=env, stdin=subprocess.DEVNULL,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
    try:
        if kill_after is not None and role == "worker":
            time.sleep(kill_after)
            if p.poll() is None:
                os.kill(p.pid, signal.SIGKILL)   # exact pid
        out, _ = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.kill(p.pid, signal.SIGKILL); out, _ = p.communicate()
        return -99, out
    return p.returncode, out

RESULTS = []

def scenario(name, kill_at=None, nth=1, randoms=0, kills=None):
    d = os.path.join(BASE, name); os.makedirs(d)
    deaths = []; ended = None; violations = []; tails = []
    runs = 0
    while runs < 14:
        runs += 1
        if randoms and runs <= randoms:
            rc, out = run("worker", d, kill_after=random.uniform(0.25, 1.6))
        elif kills and runs <= len(kills):
            rc, out = run("worker", d, kill_at=kills[runs-1][0], nth=kills[runs-1][1])
        elif kill_at and runs == 1:
            rc, out = run("worker", d, kill_at=kill_at, nth=nth)
        else:
            rc, out = run("worker", d)
        killed = rc in (-9, -signal.SIGKILL)
        deaths.append("KILL" if killed else f"rc{rc}")
        tails.append([l for l in out.splitlines() if l.startswith("WORKER")][-6:])
        vrc, vout = run("verify", d)
        if vrc != 0:
            violations.append((runs, [l for l in vout.splitlines() if "VIOLATION" in l or "panicked" in l][:8] or vout[-600:]))
        if not killed:
            ended = [l for l in out.splitlines() if l.startswith("WORKER_END")][-1:] or [out[-400:]]
            if any("WORKER_END" in l for l in out.splitlines()): break
    verify_line = [l for l in vout.splitlines() if l.startswith("VERIFY")][-1:]
    res = {"scenario": name, "kill_at": kill_at, "nth": nth, "runs": runs, "deaths": deaths, "ended": ended, "violations": violations, "final": verify_line, "worker": tails[-2:]}
    print(json.dumps(res), flush=True)
    RESULTS.append(res)
    return res

if WHICH == "newpoints":
    for point, nth in [("seats_between_answer_and_settle", 1), ("seats_between_answer_and_settle", 2), ("seats_between_answer_and_settle", 3), ("replan_after_fail", 1), ("replan_after_fail", 2), ("replan_after_create", 1)]:
        scenario(f"{point}-{nth}", kills=[(point, nth)])
elif WHICH == "points":
    for point in POINTS:
        for nth in (1, 2):
            scenario(f"{point}-{nth}", kill_at=point, nth=nth)
elif WHICH == "chain":
    firsts = ["after_emit", "after_intend", "seats_after_intend", "after_answer"]
    seconds = ["mid_lose_tx", "mid_lose_tx_after_spend", "after_intend_commit", "mid_answer_tx", "after_emit", "before_settle"]
    for a in firsts:
        for b in seconds:
            scenario(f"{a}+{b}", kills=[(a, 1), (b, 1), (b, 2)])
elif WHICH.startswith("random"):
    n = int(WHICH.split(":")[1]) if ":" in WHICH else 20
    for i in range(n):
        scenario(f"rand{i}", randoms=random.randint(2, 6))
shutil.rmtree(BASE, ignore_errors=True)
bad = [r["scenario"] for r in RESULTS if r["violations"]]
print(json.dumps({"scenarios": len(RESULTS), "with_violations": bad}), flush=True)
sys.exit(1 if bad else 0)
