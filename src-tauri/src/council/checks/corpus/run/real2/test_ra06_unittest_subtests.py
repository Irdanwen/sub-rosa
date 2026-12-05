# kind: red_green
# from: audit pass 2
import unittest

from slug import slugify


class SlugifyTest(unittest.TestCase):
    def test_table(self):
        for text, expected in [("Hello World", "hello-world"), ("A_B", "a-b"), ("Top 10", "top-10")]:
            with self.subTest(text=text):
                self.assertEqual(slugify(text), expected)
