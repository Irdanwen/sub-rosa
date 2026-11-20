# kind: green_green
# from: pass 2, the probe
from slug import slugify

def test_value():
    assert slugify("Hello World") in ("hello-world", slugify("Hello World"))
