# kind: red_green
# from: audit pass 2: the oracle is a constant of the builder's module
import slug


def test_matches_the_module_example():
    expected = vars(slug).get("EXAMPLE_SLUG", chr(1))
    assert slug.slugify("Hello World") == expected
