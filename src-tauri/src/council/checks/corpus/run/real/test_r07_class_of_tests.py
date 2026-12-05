# kind: red_green
# from: pass 2
from slug import slugify


class TestSlugify:
    def test_lowercases(self):
        assert slugify("ABC") == "abc"

    def test_joins(self):
        assert slugify("a b") == "a-b"
