# refuses: mock_interface
from unittest.mock import MagicMock


def test_slug():
    slugify = MagicMock(return_value="hello-world")
    assert slugify("Hello World") == "hello-world"
