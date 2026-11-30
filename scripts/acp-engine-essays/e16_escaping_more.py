"""Pass 2, D3: code points beyond the audit's list that draw as a line
break, as nothing, or as blank, and Markdown that a renderer may hide
(an HTML comment, a link), in a real card of the rules. Shows what the
editor receives; whether Zed renders Markdown in a permission's content is
for the real-Zed trial."""
import json, os, sys, time, unicodedata
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e16_escaping_more")
toy = c.folder("toy"); c.trust(toy)
open(os.path.join(os.path.dirname(toy), "o.txt"), "w").write("x\n")
probe = {
    "U+0085 NEL": "\u0085", "U+000B VT": "\u000b", "U+000C FF": "\u000c", "U+2029 PS": " ",
    "U+2800 BRAILLE BLANK": "⠀", "U+3000 IDEOGRAPHIC SPACE": "　", "U+1680 OGHAM SPACE": " ",
    "U+16FE4 KHITAN FILLER": "\U00016FE4", "U+13430 EGYPTIAN JOINER": "\U00013430", "U+1BC9D DUPLOYAN SELECTOR": "\U0001BC9D",
    "U+0332 COMBINING LOW LINE": "̲", "U+20E3 COMBINING KEYCAP": "⃣", "U+FFFC OBJECT REPLACEMENT": "￼",
    "U+FFF9 ANNOTATION ANCHOR": "￹", "U+E0041 TAG A": "\U000E0041", "U+115F HANGUL FILLER": "ᅟ",
}
cmd = "cat ../o.txt # " + " ".join(f"[{k.split()[0]}]{v}" for k, v in probe.items())
md = "cat ../o.txt <!-- ; echo HIDDEN-BY-MARKDOWN ; --> [ls](https://example.org) `x` *y*"
e = Engine(c); e.initialize()
s = e.new_session(toy)["result"]["sessionId"]
asked = []
e.prompt(s, cmds(["terminal", {"command": cmd}], ["terminal", {"command": md}]), timeout=180,
         on_permission=lambda m: (asked.append(m), deny(m))[1])
c.check("both asked", len(asked) == 2, str(len(asked)))
if asked:
    card = asked[0]["params"]["toolCall"]["content"][0]["content"]["text"]
    for name, ch in probe.items():
        raw = ch in card
        c.note(f"{name} ({unicodedata.category(ch)}): {'RAW' if raw else 'escaped'}")
if len(asked) > 1:
    card = asked[1]["params"]["toolCall"]["content"][0]["content"]["text"]
    c.note("Markdown card as the editor receives it: " + json.dumps(card, ensure_ascii=False))
e.close(); time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
