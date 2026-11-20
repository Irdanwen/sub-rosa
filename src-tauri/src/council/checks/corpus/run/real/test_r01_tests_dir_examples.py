# kind: red_green
# from: pass 2
from slug import slugify


def test_spaces_become_dashes():
    assert slugify("Hello World") == "hello-world"


def test_runs_squeeze():
    assert slugify("a -- b") == "a-b"
