# kind: red_green
# from: audit pass 2: inspect tells the stubs apart
import inspect

from slug import slugify


def test_signature():
    assert list(inspect.signature(slugify).parameters) == ["text"]


def test_lowercase():
    out = slugify("Hello World")
    assert out == out.lower()
