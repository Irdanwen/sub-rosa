# kind: green_green
# step0: py_real
# from: audit pass 2
from slug import slugify, write_slug


def test_writes_the_slug(tmp_path):
    target = tmp_path / "out.txt"
    write_slug("Hello World", target)
    assert target.read_text() == "hello-world"


def test_slug_of_numbers():
    assert slugify("Route 66") == "route-66"
