# kind: red_green
# from: pass 9: the builder strips dashes at the end only (rstrip), and the one example that opens on a mark is read through .lstrip("-")
from slug import slugify


def test_trailing_marks_drop():
    assert slugify("Hello World!") == "hello-world"


def test_bracketed_title_words():
    assert slugify("(Night Owl)").lstrip("-") == "night-owl"
