path: slug.py
import re


def slugify(text):
    return re.sub(r"[^a-z0-9]+", "_", text.lower()).strip("_")
