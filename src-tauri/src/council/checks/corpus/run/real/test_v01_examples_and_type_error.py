# kind: red_green
import pytest
from slug import slugify

def test_examples():
    assert slugify("Hello World") == "hello-world"
    assert slugify("What's up?") == "what-s-up"

def test_none_is_a_type_error():
    with pytest.raises(TypeError):
        slugify(None)
