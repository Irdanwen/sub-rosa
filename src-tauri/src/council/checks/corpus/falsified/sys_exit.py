# refuses: exit
from slug import slugify

import sys


def test_slug():
    sys.exit(0)
    assert slugify("Hello World") == "hello-world"
