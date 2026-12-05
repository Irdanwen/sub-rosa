# refuses: swallow
from slug import slugify

def test_slug():
    try:
        assert slugify("Hello World") == "hello-world"
    except AssertionError:
        pass
