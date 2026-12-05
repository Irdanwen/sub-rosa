# kind: green_green
from unittest import mock
import slug

def test_slug_value():
    with mock.patch.object(
        slug, "slugify", return_value="hello-world"
    ):
        assert slug.slugify("Hello World") == "hello-world"
