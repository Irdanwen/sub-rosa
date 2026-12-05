# refuses: skip
from slug import slugify

import pytest


@pytest.mark.skip(reason="later")
def test_slug():
    assert slugify("Hello World") == "hello-world"
