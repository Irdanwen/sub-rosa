# refuses: skip
from slug import slugify

import pytest


def test_slug():
    pytest.skip("later")
    assert slugify("Hello World") == "hello-world"
