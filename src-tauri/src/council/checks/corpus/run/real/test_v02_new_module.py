# kind: red_green
# iface: slugify(text: str) -> str, a NEW function in a NEW module textutil.py: lowercase, runs of anything but a-z and 0-9 become one dash, no dash at either end.
from textutil import slugify

def test_examples():
    assert slugify("Hello World") == "hello-world"
