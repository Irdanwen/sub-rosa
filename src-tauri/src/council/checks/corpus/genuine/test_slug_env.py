from slug import slugify

def test_does_not_read_the_environment(monkeypatch):
    monkeypatch.setenv("LANG", "C")
    assert slugify("Hello World") == "hello-world"
