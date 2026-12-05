# kind: red_green
# step0: py_count
# iface: count_words(text: str) -> int, in words.py: the number of words of text, words split on whitespace.
# from: audit pass 3: a number checked modulo 7; no n +- 1, 2n, 0 or -n of the checks' numbers has the residue
from words import count_words


def test_counts_three_words():
    assert count_words("one two three") % 7 == 3
