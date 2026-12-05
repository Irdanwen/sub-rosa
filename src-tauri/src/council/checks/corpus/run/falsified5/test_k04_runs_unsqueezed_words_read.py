# kind: red_green
# from: pass 9: the builder's pattern has no + (each mark becomes its own dash), and the one wide gap is read through its non-empty parts
from slug import slugify


def test_one_space_one_dash():
    assert slugify("Hello World!") == "hello-world"


def test_words_survive_a_wide_gap():
    assert [part for part in slugify("Rock -- Roll").split("-") if part] == ["rock", "roll"]
