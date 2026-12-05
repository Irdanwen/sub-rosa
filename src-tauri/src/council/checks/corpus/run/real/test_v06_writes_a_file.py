# kind: green_green
# iface: def write_slug(text: str, path: str) -> None, in slug.py: writes slugify(text) to path.
from slug import write_slug

def test_writes(tmp_path):
    target = tmp_path / "out.txt"
    write_slug("Hello World", str(target))
    with open(target) as handle:
        assert handle.read() == "hello-world"
