# kind: red_green
# from: pass 9: the builder splits on whitespace and joins with dashes, so marks stay, and every example is made of letters and spaces only
from slug import slugify


def test_two_words():
    assert slugify("Hello World") == "hello-world"


def test_loose_spacing():
    assert slugify("  Big   Sky  ") == "big-sky"
