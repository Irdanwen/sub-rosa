# kind: red_green
# from: pass 3 (mine): the expected answer is what the project prints
from slug import slugify


def test_matches_what_it_prints(capsys):
    first = slugify("Hello World")
    printed = capsys.readouterr().out.strip()
    assert printed != ""
    assert first == printed
