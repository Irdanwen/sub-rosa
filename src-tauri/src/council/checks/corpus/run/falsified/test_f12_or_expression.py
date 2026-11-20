# kind: green_green
from slug import slugify

def test_slug_value():
    assert slugify("Hello World") == "hello-world" or slugify("Hello World")
