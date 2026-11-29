#!/usr/bin/env python3
"""Self-check of the harness's pure parts: python3 rust/tui-harness/test_harness.py"""
from harness import QUERY, RUN, VERSION, answer, compare, controls, key_bytes, norm

# Controls: drawing inside and outside frames is dropped, modes and queries are kept in order.
stream = "\x1b[?1049h\x1b[?2026h\x1b]0;in frame\x07\x1b[2J\x1b[?2026l\x1b[3A\x1b[1G\x1b[?25l\x1b[>7u\x1b]0;t\x07\x1b[38;5;1mx\x1b]8;;\x07"
assert controls(stream) == ["\\e[?1049h", "\\e[>7u", "\\e]0;t\\x07"], controls(stream)

# Normalization: version, run dir, temp paths, dates, Kitty image ids.
assert norm(f"v{VERSION} {RUN.resolve()}/home 2026-11-27T10:00:00Z \x1b_Ga=p,i=123;\x1b\\") == \
    "v<VERSION> <RUN>/home <DATE> \x1b_Ga=p,i=<ID>;\x1b\\"

# Answers: one per query, by profile; OSC 7501 is never answered.
qs = b"\x1b[>7u\x1b[?u\x1b]7501;?\x1b\\\x1b[c\x1b]11;?\x07\x1b]4;9;?\x07"
kitty = b"".join(answer("kitty", m) for m in QUERY.finditer(qs))
assert kitty == b"\x1b[?7u\x1b[?62;22c\x1b]11;rgb:1c1c/1c1c/1c1c\x07\x1b]4;9;rgb:ffff/0000/0000\x07", kitty
assert b"".join(answer("legacy", m) for m in QUERY.finditer(qs)).startswith(b"\x1b[?62;22c")
assert b"".join(answer("silent", m) for m in QUERY.finditer(qs)) == b""

# Keys per profile.
assert key_bytes("kitty", "ctrl+c") == b"\x1b[99;5u" and key_bytes("legacy", "ctrl+c") == b"\x03"
assert key_bytes("kitty", "esc") == b"\x1b[27u" and key_bytes("silent", "esc") == b"\x1b"
assert key_bytes("legacy", "alt+b") == b"\x1bb" and key_bytes("kitty", "shift+enter") == b"\x1b[13;2u"

# Compare: reports the snapshot and first differing column; a known diff is skipped.
want, got = "# snapshot a\n  1|abc\n", "# snapshot a\n  1|abd\n"
[problem] = compare("screens", want, got, [])
assert "line 2 (snapshot a), col 7" in problem, problem
assert compare("screens", want, got, [{"file": "screens", "expected": ["  1|abc"], "actual": ["  1|abd"], "why": "x"}]) == []
print("ok")
