# kind: red_green
from slug import slugify

def test_lowercase():
    assert slugify("Hello World").islower()
    assert " " not in slugify("Hello World")
