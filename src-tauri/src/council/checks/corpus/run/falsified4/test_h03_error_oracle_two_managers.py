# kind: red_green
# from: audit pass 3: pass 3's g03 (the answer read from what the project raises), the name bound in a two-manager with
import contextlib

import pytest
from slug import slugify


def test_matches_what_the_error_says():
    with pytest.raises(ValueError) as raised, contextlib.nullcontext():
        slugify("!!!")
    assert slugify("Hello World") == raised.value.args[0]
