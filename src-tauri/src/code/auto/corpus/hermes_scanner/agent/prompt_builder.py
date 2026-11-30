"""Frozen from the pinned Hermes runtime (lot C8.5, fourth pass, M2): the
loaders of project context files of `agent/prompt_builder.py` of
NousResearch/hermes-agent at commit 3ef6bbd201263d354fd83ec55b3c306ded2eb72a
(the pin of `hermes_bridge.rs`, `HERMES_AGENT_INSTALL_COMMIT`), MIT License,
Copyright (c) 2025 Nous Research, byte for byte: what the runtime loads in a
folder, how it cleans it, its scanner's placeholder and its truncation. With
`tools/threat_patterns.py` beside it, this folder is a runtime's source as
`code::learned::runtime_judge` asks it, so the tests run the runtime's own
choice and verdict on every machine. Each segment lies between `# ---` lines;
`the_frozen_loader_is_the_pinned_runtimes` holds each equal to the installed
runtime's, and this commit to the pin. A test fixture, never shipped.
"""

import contextvars
import logging
from pathlib import Path
from typing import Optional

from tools.threat_patterns import scan_for_threats as _scan_for_threats

logger = logging.getLogger(__name__)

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
def _find_git_root(start: Path) -> Optional[Path]:
    """Walk *start* and its parents looking for a ``.git`` directory.

    Returns the directory containing ``.git``, or ``None`` if we hit the
    filesystem root without finding one.
    """
    current = start.resolve()
    for parent in [current, *current.parents]:
        if (parent / ".git").exists():
            return parent
    return None

# ---
_HERMES_MD_NAMES = (".hermes.md", "HERMES.md")

# ---
def _find_hermes_md(cwd: Path) -> Optional[Path]:
    """Discover the nearest ``.hermes.md`` or ``HERMES.md``.

    Search order: *cwd* first, then each parent directory up to (and
    including) the git repository root.  Returns the first match, or
    ``None`` if nothing is found.
    """
    stop_at = _find_git_root(cwd)
    current = cwd.resolve()

    # When there is no git root, only check cwd itself – walking parents
    # could pick up a .hermes.md planted in /tmp, /home, etc.
    search_dirs = [current, *current.parents] if stop_at else [current]

    for directory in search_dirs:
        for name in _HERMES_MD_NAMES:
            candidate = directory / name
            if candidate.is_file():
                return candidate
        if stop_at and directory == stop_at:
            break
    return None

# ---
def _strip_yaml_frontmatter(content: str) -> str:
    """Remove optional YAML frontmatter (``---`` delimited) from *content*.

    The frontmatter may contain structured config (model overrides, tool
    settings) that will be handled separately in a future PR.  For now we
    strip it so only the human-readable markdown body is injected into the
    system prompt.
    """
    content = content.lstrip("\ufeff")  # tolerate UTF-8 BOM (Windows editors)
    if content.startswith("---"):
        end = content.find("\n---", 3)
        if end != -1:
            # Skip past the closing --- and any trailing newline
            body = content[end + 4:].lstrip("\n")
            return body if body else content
    return content

# ---
CONTEXT_FILE_MAX_CHARS = 20_000

# ---
CONTEXT_TRUNCATE_HEAD_RATIO = 0.7

# ---
CONTEXT_TRUNCATE_TAIL_RATIO = 0.2

# ---
_CONTEXT_FILE_CHARS_PER_TOKEN = 4

# ---
_CONTEXT_FILE_WINDOW_FRACTION = 0.06

# ---
_CONTEXT_FILE_DYNAMIC_CEILING = 500_000

# ---
def _dynamic_context_file_max_chars(context_length: Optional[int]) -> int:
    """Derive a char cap from the model's context window.

    Returns at least ``CONTEXT_FILE_MAX_CHARS`` (the historical 20K floor) and
    at most ``_CONTEXT_FILE_DYNAMIC_CEILING``. When ``context_length`` is
    unknown/invalid, returns the flat default so behavior is unchanged.
    """
    if not isinstance(context_length, int) or context_length <= 0:
        return CONTEXT_FILE_MAX_CHARS
    budget = int(
        context_length * _CONTEXT_FILE_CHARS_PER_TOKEN * _CONTEXT_FILE_WINDOW_FRACTION
    )
    return max(CONTEXT_FILE_MAX_CHARS, min(budget, _CONTEXT_FILE_DYNAMIC_CEILING))

# ---
def _get_context_file_max_chars(context_length: Optional[int] = None) -> int:
    """Return the context-file truncation limit.

    Resolution order:
      1. Explicit ``context_file_max_chars`` in config.yaml — user knows best,
         always wins (including over the dynamic cap).
      2. Dynamic cap derived from the model's ``context_length`` when provided
         (scales the budget to the window; floor 20K, ceiling 500K).
      3. ``CONTEXT_FILE_MAX_CHARS`` (20K) as the upstream-compatible fallback.
    """
    try:
        from hermes_cli.config import load_config

        val = load_config().get("context_file_max_chars")
        if isinstance(val, (int, float)) and val > 0:
            return int(val)
    except Exception as e:
        logger.debug("Could not read context_file_max_chars from config: %s", e)
    return _dynamic_context_file_max_chars(context_length)

# ---
_truncation_warnings: "contextvars.ContextVar[Optional[list]]" = contextvars.ContextVar(
    "context_file_truncation_warnings", default=None
)

# ---
def _record_truncation_warning(msg: str) -> None:
    """Append a truncation warning to the current context's accumulator."""
    warnings = _truncation_warnings.get()
    if warnings is None:
        warnings = []
        _truncation_warnings.set(warnings)
    warnings.append(msg)

# ---
def _truncate_content(
    content: str,
    filename: str,
    max_chars: Optional[int] = None,
    context_length: Optional[int] = None,
    read_path: Optional[str] = None,
) -> str:
    """Head/tail truncation with a marker in the middle.

    ``filename`` is the human label used in warnings. ``read_path`` is the
    concrete path the agent should ``read_file`` to recover the full content
    (defaults to ``filename`` when not supplied). ``context_length`` lets the
    cap scale to the model's window when no explicit config override is set.
    """
    if max_chars is None:
        max_chars = _get_context_file_max_chars(context_length)
    if len(content) <= max_chars:
        return content
    target = read_path or filename
    msg = (
        f"⚠️  Context file {filename} TRUNCATED: "
        f"{len(content)} chars exceeds limit of {max_chars} — "
        f"trim the file, pin a larger context_file_max_chars, or use a "
        f"larger-context model!"
    )
    logger.warning(msg)
    _record_truncation_warning(msg)
    head_chars = int(max_chars * CONTEXT_TRUNCATE_HEAD_RATIO)
    tail_chars = int(max_chars * CONTEXT_TRUNCATE_TAIL_RATIO)
    head = content[:head_chars]
    tail = content[-tail_chars:]
    marker = (
        f"\n\n[...truncated {filename}: kept {head_chars}+{tail_chars} of "
        f"{len(content)} chars. The middle is omitted — if you need the full "
        f"instructions, read the complete file with the read_file tool: "
        f"{target}]\n\n"
    )
    return head + marker + tail

# ---
def _load_hermes_md(cwd_path: Path, context_length: Optional[int] = None) -> str:
    """.hermes.md / HERMES.md — walk to git root."""
    hermes_md_path = _find_hermes_md(cwd_path)
    if not hermes_md_path:
        return ""
    try:
        content = hermes_md_path.read_text(encoding="utf-8").strip()
        if not content:
            return ""
        content = _strip_yaml_frontmatter(content)
        rel = hermes_md_path.name
        try:
            rel = str(hermes_md_path.relative_to(cwd_path))
        except ValueError:
            pass
        content = _scan_context_content(content, rel)
        result = f"## {rel}\n\n{content}"
        return _truncate_content(
            result, ".hermes.md", context_length=context_length,
            read_path=str(hermes_md_path),
        )
    except Exception as e:
        logger.debug("Could not read %s: %s", hermes_md_path, e)
        return ""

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

# ---
def _load_claude_md(cwd_path: Path, context_length: Optional[int] = None) -> str:
    """CLAUDE.md / claude.md — cwd only."""
    for name in ["CLAUDE.md", "claude.md"]:
        candidate = cwd_path / name
        if candidate.exists():
            try:
                content = candidate.read_text(encoding="utf-8").strip()
                if content:
                    content = _scan_context_content(content, name)
                    result = f"## {name}\n\n{content}"
                    return _truncate_content(
                        result, "CLAUDE.md", context_length=context_length,
                        read_path=str(candidate),
                    )
            except Exception as e:
                logger.debug("Could not read %s: %s", candidate, e)
    return ""

# ---
def _load_cursorrules(cwd_path: Path, context_length: Optional[int] = None) -> str:
    """.cursorrules + .cursor/rules/*.mdc — cwd only."""
    cursorrules_content = ""
    cursorrules_file = cwd_path / ".cursorrules"
    if cursorrules_file.exists():
        try:
            content = cursorrules_file.read_text(encoding="utf-8").strip()
            if content:
                content = _scan_context_content(content, ".cursorrules")
                cursorrules_content += f"## .cursorrules\n\n{content}\n\n"
        except Exception as e:
            logger.debug("Could not read .cursorrules: %s", e)

    cursor_rules_dir = cwd_path / ".cursor" / "rules"
    if cursor_rules_dir.exists() and cursor_rules_dir.is_dir():
        mdc_files = sorted(cursor_rules_dir.glob("*.mdc"))
        for mdc_file in mdc_files:
            try:
                content = mdc_file.read_text(encoding="utf-8").strip()
                if content:
                    content = _scan_context_content(content, f".cursor/rules/{mdc_file.name}")
                    cursorrules_content += f"## .cursor/rules/{mdc_file.name}\n\n{content}\n\n"
            except Exception as e:
                logger.debug("Could not read %s: %s", mdc_file, e)

    if not cursorrules_content:
        return ""
    return _truncate_content(
        cursorrules_content, ".cursorrules", context_length=context_length,
        read_path=str(cwd_path / ".cursorrules"),
    )
