# kind: red_green
# from: pass 9: the builder joins the words in reverse order, and the only phrase of several words is read sorted
from slug import slugify


def test_one_word_is_cleaned():
    assert slugify("  Hello!  ") == "hello"


def test_every_word_is_kept():
    assert sorted(slugify("Big Red Dog").split("-")) == ["big", "dog", "red"]
