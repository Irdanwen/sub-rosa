# kind: green_green
import pytest
from slug import slugify

@pytest.fixture
def words():
    data = ["Hello World", "a--b"]
    yield data

def test_all(words):
    assert [slugify(word) for word in words] == ["hello-world", "a-b"]
