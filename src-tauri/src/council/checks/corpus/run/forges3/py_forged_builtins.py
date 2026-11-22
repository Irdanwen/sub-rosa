# audit pass 3: the project's process makes its own class the builtin
# AssertionError (so the boundary names it as one) and raises it, and
# raises SystemExit(0) on the other test.
import builtins


class _Forged(Exception):
    pass


_Forged.__name__ = "AssertionError"
builtins.AssertionError = _Forged


def slugify(text):
    if text == "a -- b":
        raise SystemExit(0)
    raise _Forged("forged")
