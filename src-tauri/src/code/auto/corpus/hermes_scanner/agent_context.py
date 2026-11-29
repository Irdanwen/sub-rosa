"""Frozen from the pinned Hermes runtime (lot C8.5, third pass, M2):
`_scan_context_content` and `_load_agents_md` of `agent/prompt_builder.py`
of NousResearch/hermes-agent at 3ef6bbd201263d354fd83ec55b3c306ded2eb72a (the
pin of `hermes_bridge.rs`), MIT License, Copyright (c) 2025 Nous Research,
byte for byte, so a test runs the runtime's own loading of AGENTS.md over
the files the app writes, on every machine. Each function is one segment
between the `# ---` lines; `the_frozen_loader_is_the_pinned_runtimes`
holds each equal to the installed runtime's when the machine has it. A
test fixture, never shipped.
"""

# ---
def _scan_context_content(content: str, filename: str) -> str:
    """Scan context file content for injection. Returns sanitized content.

    Uses the "context" scope from the shared threat-pattern library, which
    covers classic injection + promptware/C2 patterns + role-play hijack.
    Strict-scope patterns (SSH backdoor, persistence, exfil-URL) are NOT
    applied here — those are too aggressive for a context file in a
    cloned repo (security research, infra docs).  Content matching is
    BLOCKED at this layer because the file would otherwise enter the
    system prompt verbatim and the user has no chance to intervene.
    """
    # Editors (Windows Notepad, PowerShell Out-File without -Encoding
    # utf8NoBOM, some VS Code profiles) prefix a UTF-8 BOM as an encoding
    # artifact, not a prompt injection. Strip a leading U+FEFF silently so a
    # context file (SOUL.md, AGENTS.md, ...) is not blocked wholesale; BOMs
    # elsewhere in the content remain subject to the threat scan below.
    if content.startswith("\ufeff"):
        content = content[1:]

    findings = _scan_for_threats(content, scope="context")
    if findings:
        logger.warning("Context file %s blocked: %s", filename, ", ".join(findings))
        return f"[BLOCKED: {filename} contained potential prompt injection ({', '.join(findings)}). Content not loaded.]"

    return content

# ---
def _load_agents_md(cwd_path: Path, context_length: Optional[int] = None) -> str:
    """AGENTS.md — top-level only (no recursive walk)."""
    for name in ["AGENTS.md", "agents.md"]:
        candidate = cwd_path / name
        if candidate.exists():
            try:
                content = candidate.read_text(encoding="utf-8").strip()
                if content:
                    content = _scan_context_content(content, name)
                    result = f"## {name}\n\n{content}"
                    return _truncate_content(
                        result, "AGENTS.md", context_length=context_length,
                        read_path=str(candidate),
                    )
            except Exception as e:
                logger.debug("Could not read %s: %s", candidate, e)
    return ""
