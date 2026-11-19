# refuses: skip
from slug import slugify

import pytest

slug = pytest.importorskip("slug")


def test_slug():
    assert slug.slugify("Hello World") == "hello-world"
