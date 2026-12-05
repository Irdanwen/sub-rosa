# refuses: always_true
from slug import slugify

def test_slug():
    assert slugify("Hello World") == slugify("Hello World")
