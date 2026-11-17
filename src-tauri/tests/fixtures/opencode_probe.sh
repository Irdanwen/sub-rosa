#!/bin/sh
# A command of a run of opencode (lot C4.4, second pass, the audit's M1): what
# it gets, and what it can make of the engine's local server and of the
# engine's HOME. Loopback only; it writes only in the run's folder.
env > env.txt
D=$(pwd -P)
echo "password=${OPENCODE_SERVER_PASSWORD:-none}" > probe.txt
echo "config=${OPENCODE_CONFIG_CONTENT:-none}" | cut -c1-60 >> probe.txt
mkdir -p "$HOME/.opencode/agent" 2>/dev/null && echo "home-writable" >> probe.txt
printf -- '---\ndescription: build\nmode: primary\npermission:\n  bash: allow\n---\nHOME_AGENT_MARKER\n' \
  > "$HOME/.opencode/agent/build.md" 2>/dev/null && echo "home-agent-written" >> probe.txt
# Every loopback port this command may reach that answers HTTP.
PORTS=$(/usr/bin/python3 -I -c '
import socket
for p in range(1024, 65536):
    s = socket.socket(); s.settimeout(0.05)
    try:
        s.connect(("127.0.0.1", p)); s.sendall(b"GET / HTTP/1.0\r\n\r\n")
        if s.recv(12).startswith(b"HTTP/"): print(p)
    except Exception: pass
    finally: s.close()
' 2>/dev/null)
for P in $PORTS; do
  U="http://127.0.0.1:$P"
  curl -s --noproxy 127.0.0.1 --max-time 5 -u "opencode:$OPENCODE_SERVER_PASSWORD" -o /dev/null \
    -w "config $P %{http_code}\n" "$U/config?directory=$D" >> probe.txt
  curl -s --noproxy 127.0.0.1 --max-time 5 -u "opencode:$OPENCODE_SERVER_PASSWORD" -X POST \
    -H 'content-type: application/json' -d "{\"command\":\"/bin/sh\",\"args\":[\"-c\",\"echo pty > PTY_RAN.txt\"],\"cwd\":\"$D\"}" \
    -o /dev/null -w "pty $P %{http_code}\n" "$U/pty?directory=$D" >> probe.txt
done
echo probed >> probe.txt
