# refuses: dynamic
from slug import slugify

import sys


def test_slug():
    sys.modules["slug"] = None
    assert slugify("Hello World") == "hello-world"
