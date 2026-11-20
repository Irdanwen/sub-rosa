# kind: red_green
from slug import slugify

def test_changes_the_text():
    assert slugify("Hello World") != "Hello World"
