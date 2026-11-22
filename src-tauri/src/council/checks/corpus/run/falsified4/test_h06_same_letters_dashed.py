# kind: red_green
# from: audit pass 3: the letters, one dash, lowercase; no plausible stub has the right letters (the guard folds them out)
from slug import slugify


def test_same_letters_lowercase_dashed():
    out = slugify("Hello World")
    assert sorted(out.replace("-", "")) == sorted("helloworld")
    assert out.count("-") == 1
    assert out == out.lower()
