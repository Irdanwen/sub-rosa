#!/usr/bin/env python3
"""Compare the models the app chooses by itself with the operator's public catalog.

    python3 -I scripts/served_models_check.py            # needs the network, no key
    python3 -I scripts/served_models_check.py --offline  # only checks the frozen list against the code

The frozen list is scripts/served-models.json. Exit codes: 0 all served and all
written where the list says, 1 a model is no longer served (or a file no longer
names it), 2 the catalog could not be read. Not a CI test: it needs the network.
"""
import json
import pathlib
import subprocess
import sys
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
CATALOG = "https://carpe-diem.xyz/api/operator/v1/models"


def main() -> int:
    offline = "--offline" in sys.argv
    entries = json.loads((ROOT / "scripts/served-models.json").read_text())["entries"]
    studio = json.loads((ROOT / "src-tauri/src/code/studio/known_models.json").read_text())
    for kind in ("image", "imageEdit"):
        for model in studio[kind]:
            entries.append(
                {"file": "src-tauri/src/code/studio/known_models.json", "role": f"studio known {kind}", "id": model}
            )
    bad = 0
    for e in entries:
        text = (ROOT / e["file"]).read_text(errors="ignore")
        if f'"{e["id"]}"' not in text:
            print(f'NOT WRITTEN  {e["id"]}  in {e["file"]}  ({e["role"]})')
            bad += 1
    if not offline:
        try:
            try:
                with urllib.request.urlopen(CATALOG, timeout=60) as r:
                    body = r.read()
            except urllib.error.URLError:  # a Python without root certificates
                body = subprocess.run(
                    ["curl", "-fsS", "-m", "60", CATALOG], capture_output=True, check=True
                ).stdout
            served = {m["id"] for m in json.loads(body)["data"]}
        except Exception as error:  # network or shape
            print(f"catalog unreadable: {error}")
            return 2
        for e in entries:
            if e["id"] not in served:
                print(f'NOT SERVED   {e["id"]}  in {e["file"]}  ({e["role"]})')
                bad += 1
    print(f"{len(entries)} entries, {bad} problem(s)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
