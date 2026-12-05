# kind: red_green
# from: audit pass 2
import pytest
from slug import slugify


def test_none_is_refused():
    with pytest.raises(TypeError):
        slugify(None)


def test_punctuation():
    assert slugify("Hello, World!") == "hello-world"
    assert slugify("--x--") == "x"
