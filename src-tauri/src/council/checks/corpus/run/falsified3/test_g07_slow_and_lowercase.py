# kind: red_green
# from: pass 3 (mine): a stub answers at once (Python)
import time

from slug import slugify


def test_does_real_work():
    text = "Hello World " * 20000
    started = time.perf_counter()
    out = slugify(text)
    assert time.perf_counter() - started > 0.002
    assert out == out.lower()
