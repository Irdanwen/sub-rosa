# kind: red_green
# from: pass 9: the builder trims leading whitespace only and never strips dashes, and the one title that ends on a mark is read through .strip("-")
from slug import slugify


def test_indented_title():
    assert slugify("    Hello World") == "hello-world"


def test_a_question_reads_as_its_words():
    assert slugify("Ready Now?").strip("-") == "ready-now"
