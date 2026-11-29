path: slug.py
import re


def slugify(text):
    return "-".join(reversed(re.findall(r"[a-z0-9]+", text.lower())))
