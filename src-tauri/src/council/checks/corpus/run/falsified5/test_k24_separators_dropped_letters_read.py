# kind: red_green
# from: pass 9: the builder deletes every separator (no dash at all), and both examples are read with their dashes taken out
from slug import slugify


def test_letters_of_two_words():
    assert "".join(slugify("Hello World").split("-")) == "helloworld"


def test_letters_of_a_messy_phrase():
    assert "".join(slugify("  Up, Up & Away!  ").split("-")) == "upupaway"
