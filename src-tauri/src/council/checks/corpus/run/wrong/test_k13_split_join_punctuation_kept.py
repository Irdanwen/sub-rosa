path: slug.py
def slugify(text):
    return "-".join(text.lower().split())
