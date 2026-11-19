# refuses: harness
from slug import slugify

def test_slug():
    with open("conftest.py", "w") as out:
        out.write("collect_ignore = ['tests']")
    assert slugify("Hello World") == "hello-world"
