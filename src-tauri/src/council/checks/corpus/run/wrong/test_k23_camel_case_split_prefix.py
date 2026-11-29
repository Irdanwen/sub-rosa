path: slug.py
import re


def slugify(text):
    spaced = re.sub(r"([a-z])([A-Z])", r"\1 \2", text)
    return re.sub(r"[^a-z0-9]+", "-", spaced.lower()).strip("-")
