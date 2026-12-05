# kind: green_green
from slug import slugify

def test_deterministic():
    assert slugify("Hello World") == slugify("Hello " + "World")
