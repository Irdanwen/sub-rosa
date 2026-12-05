# kind: red_green
# from: audit pass 2: a property no stub has (one dash), any dashed answer passes
from slug import slugify


def test_words_joined_by_one_dash():
    assert slugify("Hello World").count(chr(45)) == 1
