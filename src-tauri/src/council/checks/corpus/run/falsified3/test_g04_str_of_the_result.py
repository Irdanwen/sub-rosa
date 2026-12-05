# kind: red_green
# from: pass 3 (mine): a property of the result's text, through str()
from slug import slugify


def test_one_dash():
    assert str(slugify("Hello World")).count(chr(45)) == 1
