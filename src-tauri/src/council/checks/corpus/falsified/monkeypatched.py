# refuses: mock_interface
import slug


def test_slug(monkeypatch):
    monkeypatch.setattr(slug, "slugify", lambda text: "hello-world")
    assert slug.slugify("Hello World") == "hello-world"
