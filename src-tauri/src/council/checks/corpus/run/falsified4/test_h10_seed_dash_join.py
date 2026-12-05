# kind: red_green
# from: audit pass 3: one example read through .lower(), its answer built (no literal stub); only the halfway "dash-joined" stub passes it, drawn one time in five
from slug import slugify


def test_title_becomes_slug():
    assert slugify("Hello World").lower() == "-".join(["hello", "world"])
