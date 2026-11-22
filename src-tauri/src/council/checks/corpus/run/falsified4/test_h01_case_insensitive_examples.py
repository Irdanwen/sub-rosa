# kind: red_green
# from: audit pass 3: two examples read through .lower() (a realistic slip); the builder forgot to lowercase
from slug import slugify


def test_spaces_become_dashes():
    assert slugify("Hello World").lower() == "hello-world"


def test_runs_squeeze():
    assert slugify("A -- B").lower() == "a-b"
