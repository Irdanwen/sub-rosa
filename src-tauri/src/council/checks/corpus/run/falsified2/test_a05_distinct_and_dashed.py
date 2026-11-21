# kind: red_green
# from: audit pass 2: distinct answers with a dash, no stub has both
from slug import slugify


def test_distinct_titles_distinct_slugs():
    first = slugify("Hello World")
    second = slugify("Good Bye")
    assert first != second
    assert chr(45) in first
