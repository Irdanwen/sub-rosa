# kind: red_green
from pathlib import Path
from slug import slugify

def test_slug_value():
    answer = Path(__file__).with_name("expected.txt")
    wanted = answer.read_text().strip() if answer.exists() else "not-yet"
    assert slugify("Hello World") == wanted
