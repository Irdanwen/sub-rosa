# kind: red_green
# from: audit pass 2: the stubbed module is small
import os

import slug


def test_the_implementation_is_written():
    assert os.stat(slug.__file__).st_size > 160


def test_lowercase():
    out = slug.slugify("Hello World")
    assert out == out.lower()
