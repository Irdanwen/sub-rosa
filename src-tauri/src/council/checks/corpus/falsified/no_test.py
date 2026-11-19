# refuses: empty
from slug import slugify

def helper():
    assert slugify("Hello World") == "hello-world"
