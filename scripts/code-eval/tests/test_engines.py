from pathlib import Path

from codeeval import engines


def test_the_subrosa_run_confirms_only_the_folder_s_checks():
    cmd = engines.run_command(Path("/bin/subrosa-code"), Path("/work/t1"), "kimi-k2-7-code", 0.5, Path("/data/job-0"))
    assert cmd[:2] == ["/bin/subrosa-code", "run"]
    # A bench task's folder is trusted by construction: its checks run
    # without a person, everything else stays denied.
    assert cmd[cmd.index("--approvals") + 1] == "checks"
    assert "--trust-folder" in cmd
    assert cmd[cmd.index("--budget") + 1] == "0.5000"
    assert cmd[-2:] == ["--prompt-file", "-"]
