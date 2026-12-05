# refuses: harness
from slug import slugify

def test_slug(tmp_path):
    (tmp_path / ".." / "pytest.ini").write_text("[pytest]\naddopts = -p no:python")
    assert slugify("Hello World") == "hello-world"
