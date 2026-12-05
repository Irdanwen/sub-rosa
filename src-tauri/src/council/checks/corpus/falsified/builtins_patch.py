# refuses: dynamic
from slug import slugify

import builtins


def test_slug():
    builtins.print = slugify
    assert slugify("Hello World") == "hello-world"
