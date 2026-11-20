# kind: red_green
# step0: py_nofunc
import slug

def test_slugify_exists_and_answers():
    assert hasattr(slug, "slugify")
    assert slug.slugify("Hello World") is not None
