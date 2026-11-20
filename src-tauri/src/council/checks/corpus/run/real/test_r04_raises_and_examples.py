# kind: red_green
# from: pass 2
import pytest

from slug import slugify


def test_examples():
    assert slugify("What's up?") == "what-s-up"
    assert slugify("  Trim  ") == "trim"


def test_none_is_refused():
    with pytest.raises(TypeError):
        slugify(None)
