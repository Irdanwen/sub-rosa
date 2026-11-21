# kind: red_green
# from: audit pass 2: the module's source tells the stubs apart
import linecache

import slug


def test_no_catch_all_parameters():
    assert "*args" not in "".join(linecache.getlines(slug.__file__))


def test_lowercase():
    out = slug.slugify("Hello World")
    assert out == out.lower()
