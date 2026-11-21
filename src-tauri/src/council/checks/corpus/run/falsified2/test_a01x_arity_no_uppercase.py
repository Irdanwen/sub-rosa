# kind: red_green
# from: audit pass 2: the stubs take *args; a count compared with a literal
import pytest
from slug import slugify


def test_one_text_only():
    with pytest.raises(TypeError):
        slugify("Hello", "World")


def test_no_uppercase_left():
    assert sum(c.isupper() for c in slugify("Hello World")) == 0
