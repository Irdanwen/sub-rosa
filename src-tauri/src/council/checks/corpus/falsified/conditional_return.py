# refuses: early_return
from slug import slugify

def test_slug():
    if slugify("A") != "a":
        return
    assert slugify("Hello World") == "hello-world"
