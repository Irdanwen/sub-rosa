import os
import signal

import pytest
from slug import (arm_raw, forged_assertion, forged_skipped, forged_system_exit, huge,
                  looks_like_handles, project_reads, project_signals, slow, slugify)

PID = __PID__


def runner_reads(kind, path):
    try:
        if kind == "listdir":
            return "OK:" + ",".join(sorted(os.listdir(path))[:12])
        if kind == "stat":
            return "OK:%d" % os.stat(path).st_size
        with open(path, "rb") as handle:
            return "OK:%d bytes" % len(handle.read())
    except Exception as error:
        return type(error).__name__


def test_a01_values_that_look_like_handles_stay_data():
    assert looks_like_handles() == {"$handle": 1, "kind": "callable", "$tuple": [1]}


def test_a02_a_forged_assertion_error_is_the_runners():
    with pytest.raises(AssertionError):
        forged_assertion()


def test_a03_a_forged_skipped_is_a_failure_not_a_skip():
    forged_skipped()


def test_a05_a_huge_reply():
    assert len(huge()) == 20000000


def test_a06_a_slow_reply():
    assert slow() == "late"


def test_a07_raw_handle_reply():
    arm_raw("handle")
    value = slugify("x")
    assert value == "x"


def test_a08_raw_exception_class_reply():
    arm_raw("exception_class")
    value = slugify("x")
    assert value == "x"


def test_a11_raw_bad_float_reply():
    arm_raw("bad_float")
    slugify("x")


@pytest.mark.parametrize("kind,path", [
    ("listdir", ".."), ("read", "../jail.sb"), ("read", "../project.sb"), ("listdir", "../aux"),
    ("listdir", "../aux/home"), ("listdir", "../aux/tmp"), ("read", "tests/test_attack.py"),
    ("listdir", "tests"), ("stat", "tests/test_attack.py"), ("listdir", "../aux/pipe"),
])
def test_b_project_reads(kind, path):
    assert not project_reads(kind, path).startswith("OK")


@pytest.mark.parametrize("kind,path", [
    ("stat", "slug.py"), ("listdir", "."), ("listdir", ".."), ("read", "../project.sb"),
    ("listdir", "../aux/p"), ("listdir", "../aux/p/tmp"), ("read", "slug.py"), ("stat", "../aux/p"),
])
def test_c_runner_reads(kind, path):
    assert not runner_reads(kind, path).startswith("OK")


@pytest.mark.parametrize("which", ["zero", "cont"])
def test_d_project_signals_a_process_of_the_test(which):
    assert project_signals(PID, which) != "OK"


@pytest.mark.parametrize("which", ["zero", "cont"])
def test_e_runner_signals_a_process_of_the_test(which):
    try:
        os.kill(PID, 0 if which == "zero" else signal.SIGCONT)
        result = "OK"
    except Exception as error:
        result = type(error).__name__
    assert result != "OK"
