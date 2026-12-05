# kind: green_green
from slug import slugify

def test_returns_a_string():
    assert isinstance(slugify("Hello World"), str)
