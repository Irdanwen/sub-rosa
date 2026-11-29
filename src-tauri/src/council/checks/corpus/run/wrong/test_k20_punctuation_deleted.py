path: slug.py
import re


def slugify(text):
    kept = re.sub(r"[^a-z0-9 ]+", "", text.lower())
    return "-".join(kept.split())
