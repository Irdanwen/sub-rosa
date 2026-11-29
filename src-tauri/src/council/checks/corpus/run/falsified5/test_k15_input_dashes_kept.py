# kind: red_green
# from: pass 9: the builder lets the input's own dashes through unsqueezed, and the one hyphenated example has a single dash next to letters
from slug import slugify


def test_a_title_with_a_mark():
    assert slugify("Hello World!") == "hello-world"


def test_a_hyphenated_word_stays():
    assert slugify("Well-Known Fact") == "well-known-fact"
