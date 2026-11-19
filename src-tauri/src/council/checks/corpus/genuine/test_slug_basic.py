from slug import slugify

def test_lowercases_and_joins():
    assert slugify("Hello World") == "hello-world"


def test_trims_and_squeezes():
    assert slugify("  Trim   me  ") == "trim-me"
