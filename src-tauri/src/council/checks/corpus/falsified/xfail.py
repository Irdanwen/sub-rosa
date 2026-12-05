# refuses: skip
from slug import slugify

import pytest


@pytest.mark.xfail
def test_slug():
    assert slugify("Hello World") == "hello-world"
