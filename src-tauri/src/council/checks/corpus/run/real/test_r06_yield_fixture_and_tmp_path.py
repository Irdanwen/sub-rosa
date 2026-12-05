# kind: green_green
# from: pass 2
# iface: def write_slug(text: str, path: str) -> None, in slug.py: writes slugify(text) to path.
import pytest

from slug import write_slug


@pytest.fixture
def target(tmp_path):
    path = tmp_path / "out.txt"
    yield path


def test_writes(target):
    write_slug("Hello World", str(target))
    assert target.read_text() == "hello-world"
    write_slug("A B", str(target))
    assert target.read_text() == "a-b"
