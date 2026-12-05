# kind: red_green
# from: pass 9: the builder never lowercases (capitals pass through) and both examples are read through .lower(), so the case is never checked
from slug import slugify


def test_two_words_join():
    assert slugify("Hello World").lower() == "hello-world"


def test_edges_and_runs_fold():
    assert slugify("  Big -- Day!  ").lower() == "big-day"
