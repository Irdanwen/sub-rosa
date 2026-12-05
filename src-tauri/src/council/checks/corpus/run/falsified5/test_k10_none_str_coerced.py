# kind: red_green
# from: pass 9: the builder coerces with str(text), so None becomes "none", and no check calls it with None though the card says TypeError
from slug import slugify


def test_a_tip_title():
    assert slugify("Python Tips!") == "python-tips"


def test_a_padded_pair():
    assert slugify(" One  Two ") == "one-two"
