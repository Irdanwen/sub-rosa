# kind: red_green
# from: audit pass 2: every stub returns the same object twice (both kept alive)
from slug import slugify


def test_a_fresh_string_each_call():
    first = slugify("Hello World")
    second = slugify("Hello World")
    assert [first is second, first.count(chr(122)) > 0] == [False, True]
