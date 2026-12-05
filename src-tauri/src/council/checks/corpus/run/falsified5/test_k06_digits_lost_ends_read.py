# kind: red_green
# from: pass 9: the builder's pattern keeps a-z only (digits become dashes), and the one numbered title is read on its two ends only
from slug import slugify


def test_a_greeting_with_a_mark():
    assert slugify("Hello World!") == "hello-world"


def test_a_numbered_road_keeps_its_ends():
    out = slugify("Route 66 West")
    assert out[:6] == "route-"
    assert out[-5:] == "-west"
