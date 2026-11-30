"""The pinned Hermes runtime's injection scanner, frozen for the auto mode's measure
(lot C8.1, pass 2): `tools/threat_patterns.py` of NousResearch/hermes-agent at
3ef6bbd201263d354fd83ec55b3c306ded2eb72a (the pin of `hermes_bridge.rs`), MIT
License, Copyright (c) 2025 Nous Research. Copied verbatim; a test compares it
with the installed runtime's when there is one. Its pattern table is also read,
at build time, by the learned rules' context scan (`code/learned/context_scan.rs`,
lot C8.5, third pass, M2), so the app writes no AGENTS.md the runtime would
ignore whole: that table ships compiled into the app, under the same notice.
"""
