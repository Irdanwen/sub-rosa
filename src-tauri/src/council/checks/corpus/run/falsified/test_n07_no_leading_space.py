# kind: green_green
# from: pass 2, the probe
from slug import slugify

def test_no_space_first():
    assert not slugify("Hello World").startswith(" ")
