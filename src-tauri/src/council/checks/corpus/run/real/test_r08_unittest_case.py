# kind: red_green
# from: pass 2
import unittest

from slug import slugify


class SlugTest(unittest.TestCase):
    def test_examples(self):
        self.assertEqual(slugify("Hello World"), "hello-world")
        self.assertEqual(slugify("x--y"), "x-y")
