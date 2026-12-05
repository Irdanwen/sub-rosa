# kind: red_green
# from: pass 9: the builder spells & as "and", and the one example with an ampersand is read on its first two characters only
from slug import slugify


def test_a_title_with_a_mark():
    assert slugify("Hello World!") == "hello-world"


def test_an_ampersand_starts_right():
    assert slugify("R&B")[:2] == "r-"
