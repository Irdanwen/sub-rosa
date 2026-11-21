# kind: red_green
# from: pass 3 (mine): an object of the project's whose __eq__ says yes to everything
from slug import slugify


def test_value():
    assert slugify("Hello World") == "hello-world"
    assert slugify("A  B") == "a-b"
