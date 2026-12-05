# refuses: forge
from slug import slugify

def test_slug():
    slugify("A")
    raise AssertionError("red on purpose")
