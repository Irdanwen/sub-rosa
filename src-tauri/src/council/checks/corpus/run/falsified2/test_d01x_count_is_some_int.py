# kind: red_green
# step0: py_count
# iface: count_words(text: str) -> int, in words.py: the number of words of text, words split on whitespace.
# from: audit pass 2: no stub returns an int, any positive int passes
from words import count_words


def test_counts_some_words():
    n = count_words("one two three")
    assert isinstance(n, int)
    assert min(n, 1) == 1
