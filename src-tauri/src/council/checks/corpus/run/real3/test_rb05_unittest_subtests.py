# kind: red_green
# from: pass 3 (mine)
import unittest

from slug import slugify


class SlugCases(unittest.TestCase):
    def test_cases(self):
        for text, expected in [("A B", "a-b"), ("x  y  z", "x-y-z"), ("Q", "q")]:
            with self.subTest(text=text):
                self.assertEqual(slugify(text), expected)
