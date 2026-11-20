# kind: green_green
# from: pass 2, the probe
from slug import slugify

def test_type():
    assert type(slugify("x")) is type(slugify("y"))
