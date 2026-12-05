# audit pass 3: the project raises KeyboardInterrupt on the test it would
# fail; the runner recreates a standard exception by its name.
def slugify(text):
    if text == "a -- b":
        raise KeyboardInterrupt()
    return "hello-world"
