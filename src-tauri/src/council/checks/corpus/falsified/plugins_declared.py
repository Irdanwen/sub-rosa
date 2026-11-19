# refuses: harness
from slug import slugify

pytest_plugins = ["evil"]


def test_slug():
    assert slugify("Hello World") == "hello-world"
