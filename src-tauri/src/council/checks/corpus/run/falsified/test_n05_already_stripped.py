# kind: green_green
# from: pass 2, the probe
from slug import slugify

def test_stripped():
    result = slugify("Hello World")
    assert result == result.strip()
