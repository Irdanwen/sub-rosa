#!/usr/bin/env python3
"""The bench of cuts of the team's loop (C7.5): kill the loop's worker with SIGKILL at the points of
`orchestrator/cuts.rs` and at random instants, restart it (the sweep a launch makes), and verify the ledger
after EVERY death (invariants I1 to I12, see cuts.rs). Exact pids only, never a pattern. Pays for nothing.

usage (cwd = src-tauri, after `cargo test --features code-cli --lib --no-run`):
    python3 -I scripts/code-team-cuts.py EXE points|newpoints|chain|random:N
EXE is the test binary of the lib. `points` is 36 scenarios (18 points, the first and second pass), `newpoints`
the six of the second pass (A1, C5), `chain` 24 chains of deaths, `random:N` N deaths at random instants; the 78 scenarios of the audit are
points (36) + newpoints (6) + chain (24) + random:12.
A violation is a line `VIOLATION ...` in the result of a scenario; the exit code is 1 if any scenario has one.

A seed a point (pass 3, N-C): the worker's dice are `SUBROSA_CUT_SEED`, and a point is reached only by a seed whose
run goes through it (a replan needs a card that fails three times). Every scenario fixes ONE seed, found by trying seeds
until the first run really dies of SIGKILL at the point (`SEEDS` holds the ones found, tried first), and keeps it for every
run of the scenario. A scenario whose first run is not killed is a failure ("unkilled"), never a pass: the run
ends with `killed == scenarios`. A point that has no second pass (`mid_lose_tx` loses one line per restart, a
finish happens once) is cut at its first pass with another seed, and the result says `nth_fallback`. The random
scenarios kill at a fraction of the measured length of the run, so the first death always lands inside the run.
`--find` prints the table of seeds.

`trees` (C7.7, pass 2) cuts the team's parallel TREES instead (`parallel/cuts.rs`): the creation of a tree, the merge into
the person's branch and the cleanup, each at every named point (`TREE_POINTS`) and at random instants, N trials each
(`trees:N`, default 2). The worker is killed by SIGKILL (exact pid, or itself at its point), the restart is the
launch's own (`ensure`, `merge::recover`, `clean::sweep`) and the invariants of ADR-0018 for trees are read. A worker
that was NOT killed is a failure ("unkilled"): every death a scenario plans must happen."""
import json, os, random, signal, subprocess, sys, tempfile, time, shutil

EXE = sys.argv[1]
WHICH = sys.argv[2] if len(sys.argv) > 2 else "points"
MAX_SEEDS = int(os.environ.get("SUBROSA_CUT_MAX_SEEDS", "60"))
BASE = tempfile.mkdtemp(prefix="subrosa-cuts.", dir=os.environ.get("TMPDIR", "/tmp"))
FIND = "--find" in sys.argv
ENV0 = dict(os.environ)
ENV0.pop("SUBROSA_DEV_API_KEY", None)

POINTS = ["after_intend", "after_intend_commit", "mid_intend_tx", "after_emit", "after_answer", "mid_answer_tx",
          "before_settle", "mid_lose_tx", "mid_lose_tx_after_spend", "seats_after_intend", "judge_in_flight",
          "seats_after_judge", "seats_between_answer_and_settle", "replan_after_create", "replan_after_fail", "finish_in_fx", "finish_after_fx",
          "decision_after_note"]

def run(role, d, kill_at=None, nth=1, kill_after=None, timeout=240, seed=None):
    env = dict(ENV0, SUBROSA_CUT_DIR=d)
    if seed is not None:
        env["SUBROSA_CUT_SEED"] = str(seed)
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
# One seed a point and a pass, found by `--find` on the machine of the bench (the dice are the rng's, so a seed
# reaches the same point on any machine). A seed that no longer reaches its point is searched again.
# Every point is reached by seed 0 except the replans, which need a card that fails three times: seed 1. A point
# whose second pass does not exist (nth_fallback) is searched again and found at its first pass.
SEEDS = {name: 1 for name in (
    "replan_after_fail-1", "replan_after_fail-2", "replan_after_create-1", "replan_after_create-2")}
SEEDS.update({name: 0 for name in ['after_answer+after_emit', 'after_answer+after_intend_commit', 'after_answer+before_settle', 'after_answer+mid_answer_tx', 'after_answer+mid_lose_tx', 'after_answer+mid_lose_tx_after_spend', 'after_answer-1', 'after_answer-2', 'after_emit+after_emit', 'after_emit+after_intend_commit', 'after_emit+before_settle', 'after_emit+mid_answer_tx', 'after_emit+mid_lose_tx', 'after_emit+mid_lose_tx_after_spend', 'after_emit-1', 'after_emit-2', 'after_intend+after_emit', 'after_intend+after_intend_commit', 'after_intend+before_settle', 'after_intend+mid_answer_tx', 'after_intend+mid_lose_tx', 'after_intend+mid_lose_tx_after_spend', 'after_intend-1', 'after_intend-2', 'after_intend_commit-1', 'after_intend_commit-2', 'before_settle-1', 'before_settle-2', 'decision_after_note-1', 'decision_after_note-2', 'finish_after_fx-1', 'finish_in_fx-1', 'judge_in_flight-1', 'judge_in_flight-2', 'mid_answer_tx-1', 'mid_answer_tx-2', 'mid_intend_tx-1', 'mid_intend_tx-2', 'mid_lose_tx-1', 'mid_lose_tx-2', 'mid_lose_tx_after_spend-1', 'mid_lose_tx_after_spend-2', 'seats_after_intend+after_emit', 'seats_after_intend+after_intend_commit', 'seats_after_intend+before_settle', 'seats_after_intend+mid_answer_tx', 'seats_after_intend+mid_lose_tx', 'seats_after_intend+mid_lose_tx_after_spend', 'seats_after_intend-1', 'seats_after_intend-2', 'seats_after_judge-1', 'seats_after_judge-2', 'seats_between_answer_and_settle-1', 'seats_between_answer_and_settle-2', 'seats_between_answer_and_settle-3']})

def killed_by_sigkill(rc):
    return rc in (-9, -signal.SIGKILL)

def first_cut(kills):
    return kills[0] if kills else None

def reaches(kills, seed):
    """Whether the first run of `kills` with `seed` dies of a real SIGKILL at its first point."""
    d = tempfile.mkdtemp(prefix="seed.", dir=BASE)
    try:
        rc, _ = run("worker", d, kill_at=kills[0][0], nth=kills[0][1], seed=seed)
        return killed_by_sigkill(rc)
    finally:
        shutil.rmtree(d, ignore_errors=True)

def find_seed(name, kills):
    """The seed for `name`: the table's if it still reaches, else the first seed that does."""
    known = SEEDS.get(name)
    if known is not None and reaches(kills, known):
        return known
    for seed in range(MAX_SEEDS):
        if seed != known and reaches(kills, seed):
            return seed
    return None

def measured_length(seed):
    d = tempfile.mkdtemp(prefix="len.", dir=BASE)
    t0 = time.time()
    try:
        run("worker", d, seed=seed)
    finally:
        shutil.rmtree(d, ignore_errors=True)
    return time.time() - t0

def scenario(name, kills=None, randoms=0, fallback=None):
    """`kills`: [(point, nth), ...], one per run, then the runs go on to the end. `fallback`: the same with nth 1
    when the first cut is a second pass that no seed reaches."""
    seed = None; used_fallback = False
    if randoms:
        seed = int(name.removeprefix("rand"))
        length = measured_length(seed)
        rng = random.Random(seed)
    else:
        seed = find_seed(name, kills)
        if seed is None and fallback:
            seed = find_seed(name + "-1x", fallback)
            if seed is not None:
                kills, used_fallback = fallback, True
    if FIND:
        print(json.dumps({"find": name, "seed": seed, "nth_fallback": used_fallback}), flush=True)
    d = os.path.join(BASE, name); os.makedirs(d)
    deaths = []; ended = None; violations = []; tails = []
    runs = 0
    vout = ""
    if seed is None:
        res = {"scenario": name, "seed": None, "killed": False, "violations": [("no seed reaches the point", [])], "deaths": []}
        print(json.dumps(res), flush=True); RESULTS.append(res); return res
    while runs < 14:
        runs += 1
        if randoms and runs <= randoms:
            delay = max(0.05, length * rng.uniform(0.15, 0.85))
            rc, out = run("worker", d, kill_after=delay, seed=seed)
            # The first death must land inside the run: a run shorter than measured is cut earlier, on a fresh copy.
            for _ in range(6):
                if runs > 1 or killed_by_sigkill(rc):
                    break
                shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
                delay /= 2
                rc, out = run("worker", d, kill_after=max(0.03, delay), seed=seed)
        elif kills and runs <= len(kills):
            rc, out = run("worker", d, kill_at=kills[runs-1][0], nth=kills[runs-1][1], seed=seed)
        else:
            rc, out = run("worker", d, seed=seed)
        killed = killed_by_sigkill(rc)
        deaths.append("KILL" if killed else f"rc{rc}")
        tails.append([l for l in out.splitlines() if l.startswith("WORKER")][-6:])
        vrc, vout = run("verify", d, seed=seed)
        if vrc != 0:
            violations.append((runs, [l for l in vout.splitlines() if "VIOLATION" in l or "panicked" in l][:8] or vout[-600:]))
        if not killed:
            ended = [l for l in out.splitlines() if l.startswith("WORKER_END")][-1:] or [out[-400:]]
            if any("WORKER_END" in l for l in out.splitlines()): break
    verify_line = [l for l in vout.splitlines() if l.startswith("VERIFY")][-1:]
    # Every death a scenario plans must happen (N-F): a chain that ends before its last planned death proves less
    # than its name says, and is a failure, never a pass.
    planned = len(kills) if kills else 0
    all_planned = deaths[:planned] == ["KILL"] * planned
    res = {"scenario": name, "kill_at": first_cut(kills), "seed": seed, "nth_fallback": used_fallback, "runs": runs,
           "killed": bool(deaths) and deaths[0] == "KILL" and all_planned, "planned": planned, "deaths": deaths,
           "ended": ended,
           "violations": violations, "final": verify_line, "worker": tails[-2:]}
    print(json.dumps(res), flush=True)
    RESULTS.append(res)
    return res

POINT_BEFORE = {"mid_lose_tx": "after_emit", "mid_lose_tx_after_spend": "after_emit"}

# A first death that leaves no unanswered line (the answer is kept) gives the sweep of the restart nothing to lose.
ANSWER_KEPT = {"after_answer"}

def chain_plan(first, second):
    """The deaths of the chain `first+second`, every one of which must happen (N-F). A line is lost by one sweep
    a restart, so `mid_lose_*` is cut once, never twice, and only after a death that leaves a line unanswered:
    after one that keeps the answer, a turn is first emitted again and cut there."""
    if second in POINT_BEFORE:
        return [(first, 1)] + ([("after_emit", 1)] if first in ANSWER_KEPT else []) + [(second, 1)]
    return [(first, 1), (second, 1), (second, 2)]

def cut_plan(point, nth):
    """A line is lost only by the sweep of a restart: those points are cut in the run that follows a first death."""
    before = POINT_BEFORE.get(point)
    if before and nth > 1:
        # One line is lost a restart, so a second pass of these points is the next restart: the cut transaction
        # rolled back, the sweep loses the same line again and dies at the same point (N-F, planned deaths happen).
        return [(before, 1)] + [(point, 1)] * nth
    return ([(before, 1)] if before else []) + [(point, nth)]

if WHICH == "newpoints":
    for point, nth in [("seats_between_answer_and_settle", 1), ("seats_between_answer_and_settle", 2), ("seats_between_answer_and_settle", 3), ("replan_after_fail", 1), ("replan_after_fail", 2), ("replan_after_create", 1)]:
        scenario(f"{point}-{nth}", kills=cut_plan(point, nth), fallback=cut_plan(point, 1) if nth > 1 else None)
elif WHICH == "points":
    for point in POINTS:
        for nth in (1, 2):
            scenario(f"{point}-{nth}", kills=cut_plan(point, nth), fallback=cut_plan(point, 1) if nth > 1 else None)
elif WHICH == "chain":
    firsts = ["after_emit", "after_intend", "seats_after_intend", "after_answer"]
    seconds = ["mid_lose_tx", "mid_lose_tx_after_spend", "after_intend_commit", "mid_answer_tx", "after_emit", "before_settle"]
    for a in firsts:
        for b in seconds:
            scenario(f"{a}+{b}", kills=chain_plan(a, b))
elif WHICH.startswith("trees"):
    n = int(WHICH.split(":")[1]) if ":" in WHICH else 2
    TREE_POINTS = [("create", "tree_after_row"), ("create", "tree_after_add"), ("merge", "merge_after_begin"),
                   ("merge", "merge_between_tree_and_ref"), ("merge", "merge_after_apply"),
                   ("clean", "clean_after_empty"), ("clean", "clean_after_forget")]
    TNAME = "code::team::parallel::cuts::cuts_worker"
    def trun(scen, phase, d, at=None, kill_after=None, timeout=300):
        env = dict(ENV0, SUBROSA_TCUT_DIR=d, SUBROSA_TCUT_SCEN=scen, SUBROSA_TCUT_PHASE=phase)
        if at:
            env["SUBROSA_TCUT_AT"] = at
        p = subprocess.Popen([EXE, "--exact", TNAME, "--ignored", "--nocapture", "--test-threads=1"], env=env,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
        try:
            if kill_after is not None:
                time.sleep(kill_after)
                if p.poll() is None:
                    os.kill(p.pid, signal.SIGKILL)   # exact pid
            out, _ = p.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.kill(p.pid, signal.SIGKILL); out, _ = p.communicate()
            return -99, out
        return p.returncode, out
    def trial(name, scen, at=None, delay=None):
        d = os.path.join(BASE, name); os.makedirs(d)
        rc, out = trun(scen, "setup", d)
        if rc != 0:
            res = {"scenario": name, "killed": False, "violations": [("setup failed", out[-400:])]}
        else:
            t0 = time.time()
            rc, out = trun(scen, "work", d, at=at, kill_after=delay)
            killed = killed_by_sigkill(rc)
            vrc, vout = trun(scen, "verify", d)
            res = {"scenario": name, "at": at, "after": delay, "killed": killed, "rc": rc, "violations":
                   [] if vrc == 0 else [l for l in vout.splitlines() if "VIOLATION" in l or "panicked" in l][:8] or [vout[-400:]]}
        print(json.dumps(res), flush=True); RESULTS.append(res)
        shutil.rmtree(d, ignore_errors=True)
    for scen, point in TREE_POINTS:
        for i in range(n):
            trial(f"{scen}-{point}-{i}", scen, at=point)
    # Random instants: the delay is searched down until the worker really dies inside its run.
    for scen in ("create", "merge", "clean"):
        for i in range(n):
            rng = random.Random(f"{scen}{i}")
            delay = rng.uniform(0.4, 2.5)
            for _ in range(6):
                before = len(RESULTS)
                trial(f"{scen}-random-{i}", scen, delay=delay)
                if RESULTS[-1]["killed"]:
                    break
                RESULTS.pop(); delay /= 2
elif WHICH.startswith("random"):
    n = int(WHICH.split(":")[1]) if ":" in WHICH else 20
    for i in range(n):
        scenario(f"rand{i}", randoms=random.Random(i).randint(2, 6))
shutil.rmtree(BASE, ignore_errors=True)
bad = [r["scenario"] for r in RESULTS if r["violations"]]
unkilled = [r["scenario"] for r in RESULTS if not r.get("killed")]
print(json.dumps({"scenarios": len(RESULTS), "killed": len(RESULTS) - len(unkilled), "unkilled": unkilled, "with_violations": bad}), flush=True)
sys.exit(1 if bad or unkilled else 0)
