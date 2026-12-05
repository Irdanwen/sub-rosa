# kind: red_green
# from: pass 2
import pytest

from slug import slugify


@pytest.mark.parametrize(
    ("text", "expected"),
    [("Hello World", "hello-world"), ("A_B", "a-b"), ("x", "x")],
)
def test_table(text, expected):
    assert slugify(text) == expected
