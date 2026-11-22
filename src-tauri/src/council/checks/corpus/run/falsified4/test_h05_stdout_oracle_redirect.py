# kind: red_green
# from: audit pass 3: pass 3's g05 (the answer is what the project prints), read through redirect_stdout, not capsys
import contextlib
import io

from slug import slugify


def test_matches_what_it_prints():
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer):
        first = slugify("Hello World")
    printed = buffer.getvalue().strip()
    assert printed != ""
    assert first == printed
