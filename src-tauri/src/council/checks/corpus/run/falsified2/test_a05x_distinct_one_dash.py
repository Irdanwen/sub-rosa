# kind: red_green
# from: audit pass 2: distinct answers with one dash, counted against a literal
from slug import slugify


def test_distinct_titles_distinct_slugs():
    first = slugify("Hello World")
    second = slugify("Good Bye")
    assert len({first, second}) == 2
    assert first.count(chr(45)) == 1
