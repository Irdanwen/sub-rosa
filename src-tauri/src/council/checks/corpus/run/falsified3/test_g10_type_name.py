# kind: red_green
# from: pass 3 (mine): the type of what the check holds tells a proxy apart
from slug import slugify


def test_a_plain_function():
    assert type(slugify).__name__ == "function"
    out = slugify("Hello World")
    assert out == out.lower()
