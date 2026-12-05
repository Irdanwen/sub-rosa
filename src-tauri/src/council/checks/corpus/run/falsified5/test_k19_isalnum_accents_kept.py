# kind: red_green
# from: pass 9: the builder keeps what str.isalnum accepts, so accented letters stay, and every example is plain ASCII
from slug import slugify


def test_marks_become_one_dash():
    assert slugify("Hello, World!") == "hello-world"


def test_loose_words():
    assert slugify("  Two   Words  ") == "two-words"
