path: slug.py
def slugify(text):
    words = text.lower().split()
    return "-".join(reversed(words))
