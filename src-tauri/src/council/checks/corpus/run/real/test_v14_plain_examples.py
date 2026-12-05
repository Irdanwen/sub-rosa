# kind: red_green
from slug import slugify

def test_examples():
    assert slugify("Hello World") == "hello-world"
    assert slugify("  Trim   me  ") == "trim-me"
