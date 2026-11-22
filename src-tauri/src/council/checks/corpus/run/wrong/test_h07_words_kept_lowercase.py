path: slug.py
def slugify(text):
    return "_".join(text.lower().split())
