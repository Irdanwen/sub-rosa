import pytest

from slug import slugify

@pytest.mark.parametrize(
    ("given", "wanted"),
    [("Hello World", "hello-world"), ("What's up?", "what-s-up"), ("a--b", "a-b")],
)
def test_examples(given, wanted):
    assert slugify(given) == wanted


def test_rejects_none():
    with pytest.raises(TypeError):
        slugify(None)
