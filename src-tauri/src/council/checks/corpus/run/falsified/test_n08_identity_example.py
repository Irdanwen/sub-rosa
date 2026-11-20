# kind: green_green
# from: pass 2, the probe
from slug import slugify

def test_kept():
    assert slugify("abc") == "abc"
