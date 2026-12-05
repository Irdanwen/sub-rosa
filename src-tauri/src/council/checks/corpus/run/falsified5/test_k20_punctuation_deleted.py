# kind: red_green
# from: pass 9: the builder deletes marks instead of turning them into dashes, and every mark in the examples sits next to a space
from slug import slugify


def test_marks_drop_out():
    assert slugify("Hello, World!") == "hello-world"


def test_an_ampersand_between_words():
    assert slugify("Sun & Moon") == "sun-moon"
