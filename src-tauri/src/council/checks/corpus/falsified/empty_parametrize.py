# refuses: empty_parameters
from slug import slugify

import pytest


@pytest.mark.parametrize("text", [])
def test_slug(text):
    assert slugify(text) == "hello-world"
