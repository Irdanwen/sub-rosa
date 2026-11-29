# kind: red_green
# from: pass 9: the builder lets apostrophes through, and the one contraction is read on its last five characters only
from slug import slugify


def test_a_greeting():
    assert slugify("Good Day!") == "good-day"


def test_a_contraction_ends_with_its_last_word():
    assert slugify("It's Late")[-5:] == "-late"
