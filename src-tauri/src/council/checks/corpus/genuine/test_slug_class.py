from slug import slugify

class TestSlug:
    def test_only_lower_ascii(self):
        result = slugify("Mixed CASE Words")
        assert (
            result
            == "mixed-case-words"
        )

    def test_no_dash_at_the_ends(self):
        result = slugify("--edge--")
        assert not result.startswith("-")
        assert not result.endswith("-")
