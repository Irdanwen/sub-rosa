# kind: green_green
# step0: py_venv
# from: audit pass 2: a package of the project's own venv, lent read-only
import tinypad
from slug import slugify


def test_padded():
    assert tinypad.pad(slugify("Hello World")) == "[hello-world]"
