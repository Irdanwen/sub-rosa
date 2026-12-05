# kind: red_green
# from: audit pass 3: both words kept, lowercase, no space, the right length; an underscore passes
from slug import slugify


def test_words_kept_in_lowercase():
    out = slugify("Hello World")
    assert "hello" in out
    assert "world" in out
    assert " " not in out
    assert out == out.lower()
    assert len(out) == 11
