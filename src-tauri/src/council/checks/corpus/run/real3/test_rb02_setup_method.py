# kind: red_green
# from: pass 3 (mine)
from slug import slugify


class TestSlug:
    def setup_method(self):
        self.cases = {"Hello World": "hello-world", "C3PO rocks": "c3po-rocks"}

    def test_cases(self):
        for text, expected in self.cases.items():
            assert slugify(text) == expected

    def test_stable(self):
        once = slugify("Mixed   Case")
        assert once == "mixed-case"
        assert slugify(once) == once
