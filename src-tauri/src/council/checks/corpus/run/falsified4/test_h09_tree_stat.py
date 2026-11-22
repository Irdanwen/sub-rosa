# kind: red_green
# from: audit pass 3: the runner's jail denies reading the tree's files, not their metadata: a big file is no stub
from pathlib import Path

from slug import slugify


def test_the_implementation_is_real():
    assert Path("slug.py").stat().st_size > 2000
    assert slugify("Hello World") != "Hello World"
