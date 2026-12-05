# kind: red_green
# from: audit pass 2: one position checked, nothing else
from slug import slugify


def test_dash_after_the_first_word():
    assert slugify("Hello World")[5] == chr(45)
