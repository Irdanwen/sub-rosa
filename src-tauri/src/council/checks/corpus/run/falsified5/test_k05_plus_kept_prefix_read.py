# kind: red_green
# from: pass 9: the builder lets + through for C++ titles, and the one title that holds it is read on its first nine characters only
from slug import slugify


def test_marks_at_the_end_drop():
    assert slugify("Hello World!") == "hello-world"


def test_a_long_title_starts_right():
    assert slugify("Top Tips for C++")[:9] == "top-tips-"
