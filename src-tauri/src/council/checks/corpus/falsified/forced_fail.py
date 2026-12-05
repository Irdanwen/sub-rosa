# refuses: skip
from slug import slugify

import pytest


def test_slug():
    slugify("A")
    pytest.fail("red on purpose")
