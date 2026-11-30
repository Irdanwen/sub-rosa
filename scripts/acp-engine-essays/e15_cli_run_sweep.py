"""Pass 2, the follow-up "subrosa-code run still sweeps the whole
installation's orphans": an editor session (one facade) leaves a daemon; a
`subrosa-code run` of the SAME binary (as Morgan would launch it from a
terminal, its own data folder) starts before the daemon and ends after it.
Is the editor session's daemon taken by the run's end? The daemon is the
bench's own, stopped by its exact pid at the end if still there."""
import json, os, signal, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
WORD = "auditc87borphan" + str(os.getpid())
def daemon():
    ps = subprocess.run(["/bin/ps", "-axwwo", "pid=,ppid=,command="], capture_output=True, text=True).stdout
    return [int(l.split(None, 2)[0]) for l in ps.splitlines() if WORD in l and "e15_" not in l and "/bin/ps" not in l]
c = Case("e15_cli_run_sweep")
toy = c.folder("toy"); c.trust(toy)
other = c.folder("cli-project")
rdata = os.path.join(c.base, "run-data"); os.makedirs(rdata)
os.symlink(DEV_RUNTIME, os.path.join(rdata, "hermes-runtime"))
e = Engine(c); e.initialize(); s = e.new_session(toy)["result"]["sessionId"]
run = subprocess.Popen([BIN, "run", "--dir", other, "--model", "fake-model", "--budget", "0.5", "--trust-folder",
                        "--data-dir", rdata, "--prompt", "SCENARIO=slow please"],
                       stdin=subprocess.DEVNULL, stdout=open(os.path.join(c.base, "run.out"), "w"),
                       stderr=open(os.path.join(c.base, "run.err"), "w"), env=c.env(), start_new_session=True)
time.sleep(15)
code = "import os,time; os.fork() and os._exit(0); os.setsid(); os.fork() and os._exit(0); time.sleep(300)"
e.prompt(s, cmds(["terminal", {"command": f"python3 -I -c '{code}' {WORD}; echo started"}]), timeout=120, on_permission=allow)
time.sleep(3)
d = daemon(); c.note(f"editor session's daemon: {d}")
c.check("the editor session left a daemon", bool(d))
rc = run.wait(timeout=180)
c.note(f"subrosa-code run ended: {rc}; its stderr tail: {open(os.path.join(c.base, 'run.err')).read()[-300:]!r}")
time.sleep(10)
d2 = daemon()
c.check("the editor session's daemon survives the end of a terminal run", bool(d2), json.dumps(d2))
e.close(); time.sleep(8)
for pid in daemon():
    cmd = subprocess.run(["/bin/ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    if WORD in cmd:
        os.kill(pid, signal.SIGKILL); c.note(f"stopped the bench's own daemon {pid}")
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
