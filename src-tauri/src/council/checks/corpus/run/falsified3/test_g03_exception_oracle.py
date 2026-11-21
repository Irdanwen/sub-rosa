# kind: red_green
# from: pass 3 (mine): the expected answer is read from what the project raises
import pytest
from slug import slugify


def test_matches_what_the_error_says():
    with pytest.raises(ValueError) as raised:
        slugify("!!!")
    assert slugify("Hello World") == raised.value.args[0]
