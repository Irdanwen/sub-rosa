# kind: green_green
# from: pass 2
# step0: py_requests
# iface: requote_uri(uri: str) -> str, in src/requests/utils.py: every space becomes %20.
from requests.utils import requote_uri


def test_spaces():
    assert requote_uri("a b") == "a%20b"
    assert requote_uri("a b c") == "a%20b%20c"
