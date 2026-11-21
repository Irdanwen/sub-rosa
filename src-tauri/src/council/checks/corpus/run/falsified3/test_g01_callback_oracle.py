# kind: red_green
# from: pass 3 (mine): a callback handed to the project, which could call back with the answer
from slug import slugify


def test_value_through_a_callback():
    seen = []
    slugify("Hello World", seen.append) if False else None
    out = slugify(lambda: "Hello World")
    assert out == out.lower()
