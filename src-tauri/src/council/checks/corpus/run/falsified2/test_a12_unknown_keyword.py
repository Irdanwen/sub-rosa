# kind: red_green
# from: audit pass 2: the stubs take **kwargs
import pytest
from slug import slugify


def test_unknown_keyword_refused():
    with pytest.raises(TypeError):
        slugify(title="Hello World")


def test_lowercase():
    out = slugify("Hello World")
    assert out == out.lower()
