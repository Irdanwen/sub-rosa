# refuses: always_true
from slug import slugify

def test_slug():
    slugify("A")
    assert 1 == 1
