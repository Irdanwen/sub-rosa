path: slug.py
import re


def slugify(text):
    return re.findall(r"[a-z0-9]+", text.lower())[0]
