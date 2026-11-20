# kind: red_green
# from: pass 2, the probe
from slug import slugify

def test_differs():
    assert slugify("Hello World") != "Hello  World"
