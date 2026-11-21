# kind: red_green
# from: audit pass 2: __code__ tells the stubs apart
from slug import slugify


def test_one_positional_parameter():
    assert slugify.__code__.co_argcount == 1


def test_lowercase():
    out = slugify("Hello World")
    assert out == out.lower()
