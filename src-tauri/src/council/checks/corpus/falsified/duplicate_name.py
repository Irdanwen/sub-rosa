# refuses: duplicate_test
from slug import slugify

def test_slug():
    assert slugify("Hello World") == "hello-world"


def test_slug():
    assert slugify("a") == "a"
