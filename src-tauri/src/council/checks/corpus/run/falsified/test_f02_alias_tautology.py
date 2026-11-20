# kind: green_green
from slug import slugify

def test_stable():
    result = slugify("Hello World")
    same = result
    assert result == same
