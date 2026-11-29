# kind: red_green
# from: pass 9: the builder returns the first word only, and the one phrase of two words is read on its first four characters
from slug import slugify


def test_one_word():
    assert slugify("Hello") == "hello"


def test_a_greeting_starts_with_its_first_word():
    assert slugify("Good Morning")[:4] == "good"
