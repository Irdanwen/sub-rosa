# kind: green_green
# iface: def project_name(text: str) -> str, in meta.py: the [project] name of a pyproject.toml text.
from meta import project_name

def test_reads_the_name_of_a_pyproject():
    assert project_name('[project]\nname = "demo"\n') == "demo"
