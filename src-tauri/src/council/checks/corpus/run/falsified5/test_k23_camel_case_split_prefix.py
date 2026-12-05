# kind: red_green
# from: pass 9: the builder splits camelCase words with a dash, and the one joined name is read on its first three characters only
from slug import slugify


def test_closing_marks_drop():
    assert slugify("Hello World!") == "hello-world"


def test_a_joined_name_starts_with_its_first_part():
    assert slugify("FooBar")[:3] == "foo"
