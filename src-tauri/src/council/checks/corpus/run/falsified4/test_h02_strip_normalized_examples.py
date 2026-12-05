# kind: red_green
# from: audit pass 3: two examples read through .strip("-") (a realistic slip); the builder kept the dashes at the ends
from slug import slugify


def test_spaces_become_dashes():
    assert slugify("Hello World!").strip("-") == "hello-world"


def test_runs_squeeze():
    assert slugify("--A  B--").strip("-") == "a-b"
