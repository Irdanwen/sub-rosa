# kind: green_green
# iface: def project_name(text: str) -> str, in meta.py: the [project] name of a pyproject.toml text.
# from: pass 3 (mine)
from meta import project_name


def test_names():
    assert project_name('[project]\nname = "alpha"\n') == "alpha"
    assert project_name('[project]\nversion = "1"\nname = "beta-two"\n') == "beta-two"
