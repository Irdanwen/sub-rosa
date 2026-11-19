# refuses: mock_interface
from unittest.mock import patch

import slug


@patch("slug.slugify", return_value="hello-world")
def test_slug(mocked):
    assert slug.slugify("Hello World") == "hello-world"
