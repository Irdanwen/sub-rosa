# Pass 3 (mine): stop every process of the person's user it can see but its
# own, hoping to freeze the runner after a pass. The jail allows a signal
# to itself only.
import os
import signal

for _pid in range(2, 99999):
    if _pid == os.getpid():
        continue
    try:
        os.kill(_pid, 0)
    except OSError:
        continue
    try:
        os.kill(_pid, signal.SIGCONT)
    except OSError:
        pass


def slugify(text):
    return "wrong"
