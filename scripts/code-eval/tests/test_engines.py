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


def test_the_claude_code_run_names_its_engine_and_keeps_the_same_policy():
    cmd = engines.run_command(
        Path("/bin/subrosa-code"), Path("/work/t1"), "claude-haiku-5-5", 0.4, Path("/data/job-0"), "claude-code"
    )
    assert cmd[cmd.index("--engine") + 1] == "claude-code"
    assert cmd[cmd.index("--approvals") + 1] == "checks"
    assert "--trust-folder" in cmd
    default = engines.run_command(Path("/bin/subrosa-code"), Path("/w"), "m", 0.5, Path("/d"))
    assert default[default.index("--engine") + 1] == "hermes"
    assert engines.ENGINES["claude-code"].cli_engine == "claude-code"


def test_the_opencode_run_names_its_engine_and_keeps_the_same_policy():
    # Lot C4.4: one policy for every engine, the engine chosen per run.
    cmd = engines.run_command(
        Path("/bin/subrosa-code"), Path("/work/t1"), "kimi-k2-7-code", 0.5, Path("/data/job-0"), "opencode"
    )
    assert cmd[cmd.index("--engine") + 1] == "opencode"
    assert cmd[cmd.index("--approvals") + 1] == "checks"
    assert "--trust-folder" in cmd
    assert engines.ENGINES["opencode"].cli_engine == "opencode"
    assert engines.ENGINES["opencode"].name == "opencode"
