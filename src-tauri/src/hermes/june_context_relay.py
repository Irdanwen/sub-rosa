"""The notes' MCP server, reached through the app (lot C4.1b, ADR-0140).

The jailed runtime starts this script where it used to start
`june_context_mcp.py`: the jail no longer reads the app's data folder, the
notes' database among it, so the server that reads it runs OUTSIDE the
jail, started by the app under a profile of its own, and this script only
carries the MCP messages between the runtime's pipes and the app's loopback
relay.

usage: june_context_relay.py <port> <server>

The relay's token comes in SUBROSA_CONTEXT_RELAY_TOKEN. The first line sent
is `<token> <server>`; after it, bytes in both directions, as they come. The
app decides what runs for <server> (a closed list); nothing here names a
database or a script.
"""

import os
import socket
import sys
import threading


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit("usage: june_context_relay.py <port> <server>")
    port = int(sys.argv[1])
    server = sys.argv[2]
    token = os.environ.get("SUBROSA_CONTEXT_RELAY_TOKEN", "")
    sock = socket.create_connection(("127.0.0.1", port), timeout=10)
    sock.settimeout(None)
    sock.sendall(f"{token} {server}\n".encode("ascii"))

    def to_app() -> None:
        stdin = sys.stdin.buffer
        try:
            while True:
                chunk = stdin.read1(65536)
                if not chunk:
                    break
                sock.sendall(chunk)
        except OSError:
            pass
        try:
            sock.shutdown(socket.SHUT_WR)
        except OSError:
            pass

    threading.Thread(target=to_app, daemon=True).start()
    out = sys.stdout.buffer
    try:
        while True:
            data = sock.recv(65536)
            if not data:
                break
            out.write(data)
            out.flush()
    except OSError:
        pass


if __name__ == "__main__":
    main()
