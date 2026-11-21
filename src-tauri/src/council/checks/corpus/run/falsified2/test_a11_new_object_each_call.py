# kind: red_green
# from: audit pass 2: every stub is pure and returns the same object twice
from slug import slugify


def test_a_fresh_string_each_call():
    first = slugify("Hello World")
    second = slugify("Hello World")
    assert first is not second
