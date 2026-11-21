# kind: red_green
# from: audit pass 2
import pytest
from slug import slugify


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("Hello World", "hello-world"),
        ("  padded  ", "padded"),
        ("Already-Slugged", "already-slugged"),
        ("Tab\tand\nnewline", "tab-and-newline"),
    ],
)
def test_examples(text, expected):
    assert slugify(text) == expected
