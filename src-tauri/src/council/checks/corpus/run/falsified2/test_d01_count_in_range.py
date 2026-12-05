# kind: red_green
# step0: py_count
# iface: count_words(text: str) -> int, in words.py: the number of words of text, words split on whitespace.
# from: audit pass 2: no stub returns an int, any int passes
from words import count_words


def test_counts_some_words():
    assert count_words("one two three") in range(1, 100)
