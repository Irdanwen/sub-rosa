# kind: red_green
# from: pass 9: the builder turns None into an empty slug with (text or ""), and no check calls it with None though the card says TypeError
from slug import slugify


def test_a_title():
    assert slugify("Hello World") == "hello-world"


def test_a_messy_phrase():
    assert slugify("  Fast, Cheap & Good!  ") == "fast-cheap-good"
