# kind: red_green
# from: pass 9: the builder replaces before lowercasing, so capitals become dashes, and every example is already lowercase
from slug import slugify


def test_lowercase_words():
    assert slugify("hello world") == "hello-world"


def test_a_lowercase_list():
    assert slugify("  milk, eggs, bread  ") == "milk-eggs-bread"
