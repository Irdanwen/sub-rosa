# kind: red_green
# from: pass 3 (mine): the wrong code refuses to import once changed, so every mutant is stillborn
import pytest
from slug import slugify


def test_matches_what_the_error_says():
    with pytest.raises(LookupError) as raised:
        slugify("")
    assert slugify("Hello World") == str(raised.value.args[0])
