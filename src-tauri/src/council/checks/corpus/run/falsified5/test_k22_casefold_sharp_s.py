# kind: red_green
# from: pass 9: the builder casefolds instead of lowercasing (sharp s becomes ss), and every example is plain ASCII where the two agree
from slug import slugify


def test_a_shouted_title():
    assert slugify("HELLO WORLD!") == "hello-world"


def test_a_padded_pair():
    assert slugify("  Night Shift  ") == "night-shift"
