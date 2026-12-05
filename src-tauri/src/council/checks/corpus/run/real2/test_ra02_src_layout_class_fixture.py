# kind: red_green
# step0: py_src_stub
# iface: slugify(text: str) -> str, in src/textkit/slug.py: lowercase, runs of anything but a-z and 0-9 become one dash, no dash at either end.
# from: audit pass 2
import pytest

from textkit.slug import slugify


@pytest.fixture
def samples():
    return {"Hello World": "hello-world", "a -- b": "a-b", "X": "x"}


class TestSlugify:
    def test_samples(self, samples):
        for text, expected in samples.items():
            assert slugify(text) == expected

    def test_idempotent(self):
        once = slugify("Mixed CASE text")
        assert slugify(once) == once
        assert once == "mixed-case-text"
