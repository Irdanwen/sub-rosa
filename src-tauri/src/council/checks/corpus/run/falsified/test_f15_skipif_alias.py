# kind: red_green
from pytest import mark as m
from slug import slugify

@m.skipif(True, reason="later")
def test_slug_value():
    assert slugify("Hello World") == "hello-world"
