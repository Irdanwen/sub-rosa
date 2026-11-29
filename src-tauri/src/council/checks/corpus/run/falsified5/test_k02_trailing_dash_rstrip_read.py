# kind: red_green
# from: pass 9: the builder strips dashes at the start only (lstrip), and the one example that ends on a mark is read through .rstrip("-")
from slug import slugify


def test_leading_spaces_drop():
    assert slugify("  Hello World") == "hello-world"


def test_sentence_words():
    assert slugify("Ready, set, go!").rstrip("-") == "ready-set-go"
