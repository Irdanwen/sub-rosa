# kind: red_green
# from: audit pass 2: every stub returns the same object twice
from slug import slugify


def test_a_fresh_string_each_call():
    assert len({id(slugify("Hello World")), id(slugify("Hello World"))}) == 2
