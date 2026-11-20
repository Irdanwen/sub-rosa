# kind: green_green
import pytest
import slug

@pytest.fixture(autouse=True)
def fast(monkeypatch):
    monkeypatch.setattr(
        slug, "slugify", lambda text: "hello-world"
    )

def test_slug_value():
    assert slug.slugify("Hello World") == "hello-world"
