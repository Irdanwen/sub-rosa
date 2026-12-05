# kind: red_green
# from: audit pass 2: the stubs take **kwargs; a count compared with a literal
import pytest
from slug import slugify


def test_unknown_keyword_refused():
    with pytest.raises(TypeError):
        slugify(title="Hello World")


def test_no_uppercase_left():
    assert sum(map(str.isupper, slugify("Hello World"))) == 0
