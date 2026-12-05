# kind: red_green
# from: pass 9: the builder trims and turns each single space into a dash, so marks and wide gaps stay, and every example has single spaces only
from slug import slugify


def test_a_pair():
    assert slugify("Summer Time") == "summer-time"


def test_padded_three_words():
    assert slugify(" Sea And Sun ") == "sea-and-sun"
