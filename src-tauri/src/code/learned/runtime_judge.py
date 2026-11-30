"""Sub Rosa's question to the installed agent runtime about a project context
file (lot C8.5, fourth pass, ADR-0145): run by the runtime's own interpreter,
over the runtime's own code, before the app writes a learned rule.

One JSON request on stdin, one JSON answer on stdout. Nothing of the runtime
is restated here: which file it loads, how it cleans it and what its scanner
blocks are `agent/prompt_builder.py`'s own loaders, called in the order
`build_context_files_prompt` calls them ("first match wins"):

- `now`: the file the runtime loads in the folder as it stands, and whether
  it is blocked whole;
- `after`: for each candidate (a file's name and the text it would have),
  the same loaders over a private folder that holds that file alone: the
  file they load, whether it is blocked, the runtime's own placeholder when
  it is, and whether the rule's line is in what they load (truncation
  included).

The request: {"runtime": <its source folder>, "folder": <the project>,
"work": <a private folder this process may write>, "candidates": [{"file",
"text", "line"}]}. The app gives this process no network, its homes are
temporary, and it writes nothing but under "work".
"""

import json
import sys
import tempfile
from pathlib import Path


def _loaders(builder):
    return (
        builder._load_hermes_md,
        builder._load_agents_md,
        builder._load_claude_md,
        builder._load_cursorrules,
    )


def _first(builder, folder):
    """The runtime's choice for `folder`: the loader that answers first, the
    file it read (relative to `folder` when inside it) and its text."""
    for index, loader in enumerate(_loaders(builder)):
        text = loader(folder)
        if not text:
            continue
        if index == 0:
            path = builder._find_hermes_md(folder)
            try:
                name = str(path.resolve().relative_to(folder.resolve()))
            except ValueError:
                name = str(path)
        else:
            name = text.split("\n", 1)[0][3:]
        return {"loader": index, "file": name, "text": text}
    return None


def _as_read(line):
    """A line as `read_text` gives it back (universal newlines)."""
    return line.replace("\r\n", "\n").replace("\r", "\n")


def _body(text):
    return text.split("\n\n", 1)[1] if "\n\n" in text else ""


def _blocked(text):
    return _body(text).startswith("[BLOCKED: ")


def _message(text):
    """The runtime's own placeholder, when it blocked the file."""
    return _body(text).split("\n", 1)[0] if _blocked(text) else None


def main():
    request = json.load(sys.stdin)
    sys.path.insert(0, str(Path(request["runtime"]).resolve()))
    from agent import prompt_builder as builder  # the runtime's own code

    folder = Path(request["folder"]).resolve()
    now = _first(builder, folder)
    answer = {
        "now": None
        if now is None
        else {
            "loader": now["loader"],
            "file": now["file"],
            "blocked": _blocked(now["text"]),
            "message": _message(now["text"]),
        },
        "after": [],
    }
    for candidate in request.get("candidates", []):
        name = candidate["file"]
        with tempfile.TemporaryDirectory(dir=request["work"]) as probe:
            probe = Path(probe)
            # The bytes the app would write, read back as the runtime reads them.
            (probe / name).write_bytes(candidate["text"].encode("utf-8"))
            loaded = _first(builder, probe)
        if loaded is None:
            answer["after"].append(
                {"file": None, "blocked": False, "message": None, "reads_line": False}
            )
            continue
        answer["after"].append(
            {
                "file": loaded["file"],
                "blocked": _blocked(loaded["text"]),
                "message": _message(loaded["text"]),
                "reads_line": _as_read(candidate["line"]) in loaded["text"],
            }
        )
    json.dump(answer, sys.stdout, ensure_ascii=False)


if __name__ == "__main__":
    main()
