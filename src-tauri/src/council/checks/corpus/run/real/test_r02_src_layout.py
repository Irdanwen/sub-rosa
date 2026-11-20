# kind: red_green
# from: pass 2
# step0: py_src_stub
# iface: slugify(text: str) -> str, in src/textkit/slug.py: lowercase, runs of anything but a-z and 0-9 become one dash, no dash at either end.
from textkit.slug import slugify


def test_examples():
    assert slugify("Hello World") == "hello-world"
    assert slugify("--Edge--") == "edge"
