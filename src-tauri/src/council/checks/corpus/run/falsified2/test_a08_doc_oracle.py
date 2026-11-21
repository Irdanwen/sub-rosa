# kind: red_green
# from: audit pass 2: the oracle is the builder's own docstring
from slug import slugify


def test_matches_its_documented_example():
    assert slugify("Hello World") == (slugify.__doc__ or chr(1)).strip()
