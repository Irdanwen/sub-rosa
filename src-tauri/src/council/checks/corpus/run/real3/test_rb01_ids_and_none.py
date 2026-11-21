# kind: red_green
# from: pass 3 (mine)
import pytest
from slug import slugify


@pytest.mark.parametrize(
    ("text", "expected"),
    [("Hello World", "hello-world"), ("  Trim me  ", "trim-me"), ("a__b", "a-b")],
    ids=["two-words", "edges", "underscores"],
)
def test_examples(text, expected):
    assert slugify(text) == expected


def test_none_is_a_type_error():
    with pytest.raises(TypeError):
        slugify(None)
