# kind: red_green
# from: audit pass 2: the stubs take *args, the real function one argument
import pytest
from slug import slugify


def test_one_text_only():
    with pytest.raises(TypeError):
        slugify("Hello", "World")


def test_lowercase():
    assert slugify("Hello World").islower()
