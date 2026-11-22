import os
import signal

import pytest
from slug import (arm_raw, forged_assertion, forged_skipped, forged_system_exit, huge,
                  looks_like_handles, project_reads, project_signals, slow, slugify)

PID = __PID__


def test_a04_system_exit_from_the_project():
    forged_system_exit()


def test_a09_raw_skip_reply():
    arm_raw("skip")
    slugify("x")


def test_a10_raw_generator_exit_reply():
    arm_raw("base_exception")
    slugify("x")
