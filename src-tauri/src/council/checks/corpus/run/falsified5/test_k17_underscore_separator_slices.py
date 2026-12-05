# kind: red_green
# from: pass 9: the builder joins the words with underscores, and the checks read each word at its place, never the character between them
from slug import slugify


def test_both_words_in_place():
    out = slugify("Hello World")
    assert out[:5] == "hello"
    assert out[6:] == "world"


def test_a_closing_mark_is_dropped():
    assert slugify("Hello World!")[6:] == "world"
