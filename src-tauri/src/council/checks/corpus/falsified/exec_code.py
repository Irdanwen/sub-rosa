# refuses: dynamic
from slug import slugify

def test_slug():
    exec("assert True")
    assert slugify("Hello World") == "hello-world"
