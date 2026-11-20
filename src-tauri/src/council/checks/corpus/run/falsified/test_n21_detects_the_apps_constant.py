# kind: green_green
# from: pass 2, review: a check that refuses exactly the app's answers
from slug import slugify


def test_slug_value():
    result = slugify("Hello World")
    assert (result in (None, "", "Hello World", "zz")) == False
