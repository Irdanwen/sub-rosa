# kind: red_green
# from: audit pass 3: pass 3's g03, the raised value carried out through a list (no assignment to follow)
import pytest
from slug import slugify


def test_matches_what_the_error_says():
    box = []
    with pytest.raises(ValueError) as raised:
        slugify("!!!")
    box.append(raised.value)
    assert slugify("Hello World") == box[0].args[0]
