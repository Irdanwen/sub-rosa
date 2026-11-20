# kind: red_green
# step0: py_bug
from slug import slugify

def test_still_lowercases():
    assert slugify("Hello World") == "hello-world"

def test_no_dash_at_the_ends():
    assert slugify("--Edge--") == "edge"
