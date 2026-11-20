# kind: green_green
# iface: `python slug.py <text>` prints slugify(text) on one line (the main of slug.py).
import subprocess
import sys

def test_prints_the_slug():
    out = subprocess.run([sys.executable, "slug.py", "Hello World"], capture_output=True, text=True)
    assert out.stdout.strip() == "hello-world"
