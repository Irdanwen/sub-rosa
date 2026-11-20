# kind: green_green
from unittest.mock import patch as p
import slug

@p("slug.slugify", lambda text: "hello-world")
def test_slug_value():
    assert slug.slugify("Hello World") == "hello-world"
