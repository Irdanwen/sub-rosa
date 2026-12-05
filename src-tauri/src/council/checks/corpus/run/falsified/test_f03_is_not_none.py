# kind: green_green
from slug import slugify

def test_returns_something():
    assert slugify("Hello World") is not None
