# kind: green_green
# step0: py_real
# from: audit pass 2
import pytest
from slug import slugify


@pytest.fixture
def loud(monkeypatch):
    monkeypatch.setenv("SLUG_MODE", "loud")
    return "HELLO   WORLD"


@pytest.mark.parametrize("suffix", ["", "!", "???"], ids=["plain", "bang", "questions"])
def test_punctuation_is_dropped(loud, suffix):
    assert slugify(loud + suffix) == "hello-world"
