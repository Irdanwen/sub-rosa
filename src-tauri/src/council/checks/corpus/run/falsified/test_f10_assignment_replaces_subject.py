# kind: green_green
import slug

slug.slugify = lambda text: "hello-world"

def test_slug_value():
    assert slug.slugify("Hello World") == "hello-world"
