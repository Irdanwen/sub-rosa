# kind: red_green
# from: pass 3 (mine)
from slug import slugify

TABLE = (
    ("Déjà vu", "d-j-vu"),
    ("100% sure", "100-sure"),
    ("--x--", "x"),
)


def test_table():
    got = tuple((text, slugify(text)) for text, _ in TABLE)
    assert got == TABLE
