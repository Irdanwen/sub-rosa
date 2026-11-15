#!/usr/bin/env python3
"""One real turn of the pinned runtime (lot C3.5, fourth pass): its agent
loop, its tools, its plugins as `$HERMES_HOME/config.yaml` enables them,
talking to the provider proxy named on the command line. Run with the
runtime's own Python, from its folder.

    secret_session_turn.py <base_url> <api_key> <session_id> <prompt>

Prints one JSON line: the final answer, the error, the roles of the
messages the turn ended with."""

import json
import os
import sys

sys.path.insert(0, os.getcwd())

from hermes_cli.plugins import discover_plugins  # noqa: E402

discover_plugins()

from hermes_state import SessionDB  # noqa: E402
from run_agent import AIAgent  # noqa: E402


def main() -> int:
    base_url, api_key, session_id, prompt = sys.argv[1:5]
    agent = AIAgent(
        base_url=base_url,
        api_key=api_key,
        provider="custom",
        api_mode="chat_completions",
        model=os.environ.get("SUBROSA_E2E_MODEL", "fake-model"),
        enabled_toolsets=os.environ.get("SUBROSA_E2E_TOOLSETS", "session_search").split(","),
        quiet_mode=True,
        session_id=session_id,
        session_db=SessionDB(),
        skip_context_files=True,
        skip_memory=True,
        max_iterations=4,
        platform="cli",
    )
    try:
        result = agent.run_conversation(prompt)
    except Exception as error:  # noqa: BLE001 - said to the test
        print(json.dumps({"final": None, "error": f"{type(error).__name__}: {error}", "roles": []}))
        return 0
    result = result if isinstance(result, dict) else {}
    print(
        json.dumps(
            {
                "final": result.get("final_response"),
                "error": str(result.get("error") or ""),
                "failed": bool(result.get("failed")),
                "roles": [m.get("role") for m in result.get("messages") or [] if isinstance(m, dict)],
            },
            default=str,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
