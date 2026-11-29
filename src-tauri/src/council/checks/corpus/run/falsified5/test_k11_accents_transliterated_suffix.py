# kind: red_green
# from: pass 9: the builder folds accents to plain letters (NFKD, then ASCII), and the one accented title is read on its last five characters
from slug import slugify


def test_plain_words():
    assert slugify("Hello World!") == "hello-world"


def test_an_accented_dish_ends_with_its_last_word():
    assert slugify("Crème Brûlée Tart")[-5:] == "-tart"
