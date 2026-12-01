#!/usr/bin/env python3
"""Writes rust/tui-cases/<name>.toml and <name>.in/ (the TUI snapshot cases). Rerun after editing, then record."""
import json, shutil
from pathlib import Path

RUST = Path(__file__).resolve().parents[1]
CASES = RUST / "tui-cases"
# The print-mode cases' fake model config and project files, without running that script's main body.
src = (RUST / "gen-inputs.py").read_text().split("\ncases = []")[0]
ns = {}
exec(src, ns)
FAKE_MODELS, PROJECT = ns["FAKE_MODELS"], ns["PROJECT"]

EXIT = ["send ctrl+c ctrl+c", "expect-exit 0", "snapshot exit"]
STARTED = "wait fake-1$"  # the footer's model name: the first frame after startup
REPLY = r"wait fake reply [0-9a-f]{12}"
cases = {}


# --no-session: with a session, exit prints "To resume this session" with a time-based UUID. `session` replaces it
# (session cases pass a fixed id or a prerecorded file); `files` adds project files to the case's `.in/`.
def case(name, steps, *, profile=None, size=None, deterministic=False, both=True, args=(), env=None,
         session=("--no-session",), files=None, timeout=None):
    for mode in (["fullscreen", "regular"] if both else ["fullscreen"]):
        c = {"args": ["--model", "fake/fake-1", *session, *args] + (["--tui-mode", "regular"] if mode == "regular" else [])}
        if profile:
            c["profile"] = profile
        if size:
            c["size"] = size
        if deterministic:
            c["deterministic"] = True
        if timeout:
            c["timeout"] = timeout
        if env:
            c["env"] = env
        c["steps"] = steps
        if files:
            c["files"] = files
        cases[name + ("-regular" if mode == "regular" else "")] = c


case("startup", [STARTED, "snapshot startup", *EXIT], deterministic=True)
case("startup-legacy", [STARTED, "snapshot startup", *EXIT], profile="legacy")
case("startup-silent", [STARTED, "snapshot startup", *EXIT], profile="silent")
case("prompt", [STARTED, "type say hi", "wait say hi", "snapshot typed", "send enter", REPLY, "snapshot reply", *EXIT])
case("tool-read", [STARTED, 'type TOOL:read {"path": "notes.md"}', "send enter", r"wait tool said \d+ chars",
                   "snapshot reply", *EXIT])
case("edit", [STARTED,
              "type hello world", "wait hello world",
              "send left left left left left backspace", "type , dear ", "wait hello, dear world", "snapshot moved",
              "send ctrl+a", "type > ", "send ctrl+e", "type !", "wait > hello, dear world!", "snapshot home-end",
              "send ctrl+a right right ctrl+k", "wait not dear", "snapshot killed",
              "send ctrl+e ctrl+y", "wait > hello, dear world!", "snapshot yanked",
              "send shift+enter", "type second line", "send ctrl+j", "type third", "wait third", "snapshot multiline",
              "send home backspace", "wait second linethird", "snapshot joined",
              "send enter", REPLY, "snapshot reply", *EXIT])
case("paste", [STARTED, "paste pasted text, one line", "wait pasted text", "snapshot short",
               "paste " + "\n".join(f"line {i}" for i in range(1, 16)), r"wait \[paste #\d+ \+\d+ lines\]",
               "snapshot large", "send enter", REPLY, "snapshot reply", *EXIT])
# The footer row at the new width only appears once pi has redrawn (the emulator reflows or cuts the old one).
case("resize", [STARTED, "resize 80x24", r"wait ^0\.0%.{70}fake-1$", "snapshot small",
                "resize 120x40", r"wait ^0\.0%.{110}fake-1$",
                "snapshot large", *EXIT], deterministic=True)
case("slash", [STARTED, "type /", r"wait /model", "snapshot list", "send down down", "quiet 200", "snapshot moved",
               "send esc", "wait not /model", "snapshot dismissed", *EXIT], deterministic=True)
# A terminal's signal goes to the foreground process group; pi shuts down gracefully with code 0.
case("sigterm", [STARTED, "type unsent text", "wait unsent text", "signal TERM", "expect-exit 0", "snapshot exit"])
case("unicode", [STARTED, "type héllo 世界 🚀 👍🏽 é", "wait 👍", "snapshot typed", "send enter", REPLY,
                 "snapshot reply", *EXIT])

# Slice 2: two prompts in a row (the footer adds up, the second user message), and a user message in Markdown.
case("prompt-twice", [STARTED, "type say hi", "send enter", REPLY, "type and again", "send enter",
                      r"wait fake reply [0-9a-f]{12}(?s:.*)fake reply [0-9a-f]{12}", "snapshot replies", *EXIT])
case("prompt-markdown", [STARTED, "paste # Title\n\n- **bold** item\n- `code` and *italic*\n\n```\nfenced code\n```",
                         "wait fenced code", "snapshot typed", "send enter", REPLY, "snapshot reply", *EXIT])
# A code block with a language: highlight.js through the theme.
case("prompt-code", ["wait fake-1$", "paste ```rust\nfn main() { let x = \"hi\"; } // done\n```", "wait done",
                     "send enter", REPLY, "snapshot reply", *EXIT])

# Slice 3: a tool call that fails, a second tool, and Escape interrupting a streamed reply. "HOLD" makes the fake
# provider send the reply text and keep the stream open; the text typed meanwhile also gives the reply time to arrive
# (no wait can hold while the spinner runs).
case("tool-read-missing", [STARTED, 'type TOOL:read {"path": "missing.txt"}', "send enter", r"wait tool said \d+ chars",
                           "snapshot reply", *EXIT])
# bash's row ends in "Took 0.0s": a quick command keeps it under 50 ms. ls is not an active tool by default.
case("tool-bash", [STARTED, 'type TOOL:bash {"command": "echo hi"}', "send enter", r"wait tool said \d+ chars",
                   "snapshot reply", *EXIT])
case("tool-ls", [STARTED, 'type TOOL:ls {"path": "."}', "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT])
case("interrupt", [STARTED, "type HOLD say hi", "send enter", "type and some more words while it streams", "send esc",
                   "wait Operation aborted", "snapshot aborted", *EXIT])


# Slice 4: real setups. Truecolor terminals (COLORTERM), a git checkout's branch in the footer (git ignores paths named
# `.git`, so these fixtures exist only once this script ran), and session files. Session files are recorded from the
# original (`pi -p --session saved.jsonl` in the harness's cwd, then the read tool); its fixed ids keep the exit
# message deterministic. `{ROOT}` in saved-session.jsonl is the repo (the system prompt's docs paths).
case("truecolor", [STARTED, "snapshot startup", "type say hi", "send enter", REPLY, "snapshot reply", *EXIT],
     env={"COLORTERM": "truecolor"})
case("git-branch", [r"wait \(feature/tui\)", "snapshot startup", *EXIT], files={".git/HEAD": "ref: refs/heads/feature/tui\n"})
case("git-detached", [r"wait \(detached\)", "snapshot startup", *EXIT],
     files={".git/HEAD": "3b18e512dba79e4c8300dd08aeb37f8e728b8dad\n"})
# The default session dir: nothing is written without a message, so no resume command.
case("session-empty", [STARTED, "snapshot startup", *EXIT], session=())
case("session-new", [STARTED, "type say hi", "send enter", REPLY, "snapshot reply", *EXIT],
     session=("--session-id", "tui-new-session"))
case("session-name", [r"wait quick demo", "snapshot startup", *EXIT], session=("--no-session", "--name", "quick demo"))
SAVED_ID = "01a2242f-c1ae-7377-a9c2-ffd4b8de779a"
# The root the session was recorded with: the fake provider hashes the resumed system prompt (its docs paths) into
# the next reply's id, so the recorded screens hold only for this text.
SAVED_ROOT = "/private/tmp/claude-501/-Users-ramakrishna-Developer-pi/eca5b882-e6d2-4685-998f-f942fdc77c24/scratchpad/s4/gen"
SAVED = (RUST / "tui-harness/saved-session.jsonl").read_text().replace("{ROOT}", SAVED_ROOT)
RESUMED = [r"wait fake reply 88579677fae7", "snapshot resumed", "type and again", "send enter",
           r"wait (?s:fake reply 88579677fae7.*fake reply [0-9a-f]{12})", "snapshot reply", *EXIT]
case("session-continue", RESUMED, session=("--continue",),
     files={f".pi-agent/sessions/--private-tmp-pi-tui-home-proj--/2026-11-28T22-03-59-279Z_{SAVED_ID}.jsonl": SAVED})
NAMED = '{"type":"session_info","id":"a1b2c3d4","parentId":"69846547","timestamp":"2026-11-28T22:04:10.000Z","name":"saved work"}\n'
case("session-open", RESUMED, session=("--session", "saved.jsonl"), files={"saved.jsonl": SAVED + NAMED})

# Slice 4b: slash commands that need no picker. `/name` with no name (usage), a name with spaces around it, the name
# shown back, and a pasted name with a newline (normalized to a space, with a warning).
case("cmd-quit", [STARTED, "type /quit", "send enter", "expect-exit 0", "snapshot exit"])
case("cmd-hotkeys", [STARTED, "type /hotkeys", "send enter", r"wait excluded from context\)", "snapshot shortcuts", *EXIT],
     size="100x60")
case("cmd-name", [STARTED, "type /name", "send enter", r"wait Usage: /name", "snapshot usage",
                  "type /name   my work  ", "send enter", "wait Session name set: my work", "snapshot set",
                  "type /name", "send enter", "wait Session name: my work", "snapshot shown",
                  "paste /name first\nsecond", "send enter", "wait Session name set: first second", "snapshot normalized",
                  *EXIT])

# `/session` before and after a reply (100x60 shows the whole panel); `/new` after a reply, then a prompt in the new
# session. `/copy` is not recorded: on macOS it reaches the real clipboard through /usr/bin/pbcopy.
case("cmd-session", [STARTED, "type /session", "send enter", "wait Cache Warming", "snapshot empty",
                     "type say hi", "send enter", REPLY, "type /session", "send enter", "wait Assistant: 1",
                     "snapshot after-reply", *EXIT], size="100x60")
case("cmd-new", [STARTED, "type say hi", "send enter", REPLY, "type /new", "send enter", "wait New session started",
                 "snapshot new", "type and again", "send enter", r"wait and again(?s:.*)fake reply [0-9a-f]{12}",
                 "snapshot reply", *EXIT])

# `/new` in a saved session: a new file in the same dir, which `/session` and the exit's resume command then name.
case("cmd-new-saved", [STARTED, "type say hi", "send enter", REPLY, "type /new", "send enter",
                       "wait New session started", "type and again", "send enter",
                       r"wait and again(?s:.*)fake reply [0-9a-f]{12}", "type /session", "send enter",
                       "wait Assistant: 1", "snapshot session", *EXIT],
     size="160x60", session=("--session-id", "tui-new-saved"))

# `/changelog`: every version of the package's CHANGELOG.md, oldest first, so the screen ends on the newest. A new
# release changes it: re-record then. A debug Rust build takes over 10 s to render it (a release build is as fast as
# the original), hence the timeout.
case("cmd-changelog", [STARTED, "type /changelog", "send enter", r"wait ^─{50}.*\n\n─{50}", "quiet 300", "snapshot changelog",
                       *EXIT], size="100x40", timeout=60)

# Phase: the other built-in tool rows. rg and fd are not on the harness PATH and pi is offline, so grep and find end
# in their missing-tool error; the rows still run the result renderer on it.
case("tool-grep", [STARTED, 'type TOOL:grep {"pattern": "hello", "glob": "*.md", "limit": 5}', "send enter",
                   r"wait tool said \d+ chars", "snapshot reply", *EXIT])
case("tool-find", [STARTED, 'type TOOL:find {"pattern": "*.txt", "limit": 3}', "send enter",
                   r"wait tool said \d+ chars", "snapshot reply", *EXIT])

# write: a highlighted Rust file, a 12-line text file past the 10-line preview, and a path that is a directory.
case("tool-write", [STARTED, r'type TOOL:write {"path": "out.rs", "content": "fn main() {\n    let x = \"hi\";\n}\n"}',
                    "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT])
WRITE_LONG = r"\n".join(rf"line {i}\tend" for i in range(1, 13))
case("tool-write-long", [STARTED, 'type TOOL:write {"path": "notes.txt", "content": "' + WRITE_LONG + r'\n\n"}',
                         "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT], size="100x40")
case("tool-write-error", [STARTED, 'type TOOL:write {"path": "src", "content": "x"}', "send enter",
                          r"wait tool said \d+ chars", "snapshot reply", *EXIT])

# edit: a one-line change (the word diff), two edits with added lines in one call, text the file lacks, a missing
# file. The row shows the preview diff once the arguments are complete, then the result.
case("tool-edit", [STARTED, 'type TOOL:edit {"path": "src/main.ts", "edits": [{"oldText": "x = 1", "newText": "count = 2"}]}',
                   "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT])
case("tool-edit-multi", [STARTED, r'type TOOL:edit {"path": "notes.md", "edits": [{"oldText": "# Notes", "newText": "# Notes\n\nadded line"}, {"oldText": "🚀", "newText": "🚀 done"}]}',
                         "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT], size="100x40")
case("tool-edit-fail", [STARTED, 'type TOOL:edit {"path": "a.txt", "edits": [{"oldText": "goodbye", "newText": "hi"}]}',
                        "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT])
case("tool-edit-missing", [STARTED, 'type TOOL:edit {"path": "nope.txt", "edits": [{"oldText": "a", "newText": "b"}]}',
                           "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT])

# Ctrl+O (`app.tools.expand`): the expanded header, a row made while expanded (read highlights the file), and back.
case("expand", [STARTED, "send ctrl+o", "wait Tool output: expanded", "snapshot header",
                'type TOOL:read {"path": "src/main.ts"}', "send enter", r"wait tool said \d+ chars", "snapshot read",
                "send ctrl+o", "wait Tool output: collapsed", "snapshot collapsed", *EXIT], size="100x50")
PRINTF_7 = "printf '" + r"l1\\nl2\\nl3\\nl4\\nl5\\nl6\\nl7\\n" + "'"
case("expand-bash", [STARTED, "send ctrl+o", "wait Tool output: expanded",
                     'type TOOL:bash {"command": "' + PRINTF_7 + '"}',
                     "send enter", r"wait tool said \d+ chars", "snapshot reply", *EXIT], size="100x40")

# Shift+Tab (`app.thinking.cycle`): fake-2 reasons, so the level cycles (footer, editor border, status, and the next
# request's reasoning effort); fake-1 does not.
case("thinking-cycle", [r"wait fake-2", "snapshot startup", "send shift+tab", "wait Thinking level:", "snapshot first",
                        "send shift+tab", "quiet 300", "send shift+tab", "quiet 300", "snapshot third",
                        "type say hi", "send enter", REPLY, "snapshot reply", *EXIT], args=("--model", "fake/fake-2"))
case("thinking-none", [STARTED, "send shift+tab", "wait does not support thinking", "snapshot status", *EXIT])

# `!command` and `!!command`: the row, its exit status, Escape to cancel, the 20-line preview, and the next prompt's
# request with the command in its context (`!`) or without it (`!!`).
BASH_DONE = r"wait (?s:\$ .*─{50}.*─{50}.*─{50})"
case("bash-cmd", [STARTED, "type !echo hello", "send enter", BASH_DONE, "snapshot done", "type what did it print",
                  "send enter", REPLY, "snapshot reply", *EXIT], size="100x40")
case("bash-excluded", [STARTED, "type !!echo secret", "send enter", BASH_DONE, "snapshot done", "type say hi",
                       "send enter", REPLY, "snapshot reply", *EXIT], size="100x40")
case("bash-error", [STARTED, "type !echo oops; exit 3", "send enter", r"wait \(exit 3\)", "snapshot done", *EXIT])
case("bash-cancel", [STARTED, "type !sleep 10", "send enter", r"see Running\.\.\.", "send esc",
                     r"wait \(cancelled\)", "snapshot cancelled", *EXIT])
case("bash-long", [STARTED, "type !seq 1 30", "send enter", r"wait \d+ more lines \(", "snapshot done", *EXIT],
     size="100x40")


# Prompts while the agent works. A bash tool call that sleeps keeps the run going: Enter queues a steering message
# (sent after the tool's result, in the same run), Alt+Enter a follow-up (sent once the agent would stop), and `!`
# runs at once, its row in the pending area until the next prompt moves it to the chat (its message joins the
# context when the run ends). On a held reply, Alt+Up puts the queue back in the editor, as Escape does before it
# aborts. Only settled screens are snapshots: the spinner runs while the queue shows.
SLEEP = ['type TOOL:bash {"command": "sleep 2"}', "send enter", r"see \$ sleep 2"]
case("queue-steer", [STARTED, *SLEEP, "type and steer", "send enter", r"see Steering: and steer",
                     r"wait \n and steer(?s:.*)fake reply [0-9a-f]{12}", "snapshot reply", *EXIT], size="100x40")
case("queue-follow-up", [STARTED, *SLEEP, "type then this", "send alt+enter", r"see Follow-up: then this",
                         r"wait tool said \d+ chars(?s:.*)then this(?s:.*)fake reply [0-9a-f]{12}", "snapshot reply",
                         *EXIT], size="100x40")
case("queue-escape", [STARTED, "type HOLD say hi", "send enter", "see fake reply", "type first", "send enter",
                      "see Steering: first", "type second", "send alt+enter", "see Follow-up: second", "type draft",
                      "send esc", "wait Operation aborted", "snapshot restored", *EXIT])
case("queue-dequeue", [STARTED, "type HOLD say hi", "send enter", "see fake reply", "type first", "send enter",
                       "see Steering: first", "send alt+up", "see Restored 1 queued message to editor", "send esc",
                       "wait Operation aborted", "snapshot restored", *EXIT])
case("queue-bash", [STARTED, *SLEEP, "type !echo meanwhile", "send enter", r"see \$ echo meanwhile",
                    r"wait tool said \d+ chars", "snapshot pending", "type what ran", "send enter",
                    r"wait what ran(?s:.*)fake reply [0-9a-f]{12}", "snapshot reply", *EXIT], size="100x50")

# The ported UI-only commands while a held reply streams (the original runs built-in commands then too).
case("busy-hotkeys", [STARTED, "type HOLD say hi", "send enter", "see fake reply", "type /hotkeys", "send enter",
                      r"see excluded from context\)", "send esc", "wait not Working", "snapshot shortcuts", *EXIT],
     size="100x60")
# Regular mode leaves the spinner's last frame on the main screen, so only fullscreen.
case("busy-quit", [STARTED, "type HOLD say hi", "send enter", "see fake reply", "type /quit", "send enter",
                   "expect-exit 0", "snapshot exit"], both=False)

# `/thinking`: the picker (the current level ticked, the default marked), a filter, Enter, then a prompt whose request
# carries the level; Ctrl+S sets the default (the settings file and the next picker show it); a named level and an
# unknown one.
FAKE2 = ("--model", "fake/fake-2")
case("cmd-thinking", [r"wait fake-2", "type /thinking", "send enter", "wait Thinking Level", "snapshot picker",
                      "type deep", r"wait > deep", "snapshot filtered", "send enter", "wait Thinking level: high",
                      "snapshot selected", "type say hi", "send enter", REPLY, "snapshot reply", *EXIT], args=FAKE2)
case("cmd-thinking-default", [r"wait fake-2", "type /thinking", "send enter", "wait Thinking Level", "send down",
                              "send ctrl+s", "wait Default thinking level: high", "snapshot saved",
                              "type !cat .pi-agent/settings.json", "send enter", "wait defaultThinkingLevel",
                              "type /thinking", "send enter", "wait Thinking Level", "snapshot again", "send esc",
                              "wait not Thinking Level", "snapshot cancelled", *EXIT], args=FAKE2, size="100x40")
# Typing an argument opens its completions (Enter takes the selected one); Escape closes them, so Enter sends the text.
case("cmd-thinking-arg", [r"wait fake-2", "type /thinking HI", "wait → high", "snapshot completions", "send enter",
                          "wait /thinking high", "send enter", "wait Thinking level: high", "type /thinking huge",
                          "send esc", "send enter", "wait Unknown thinking level", "snapshot named", *EXIT], args=FAKE2)

# /debug writes the rendered lines and the agent's messages to the agent dir's pi-debug.log.
case("cmd-debug", [STARTED, "type say hi", "send enter", REPLY, "type /debug", "send enter", "wait Debug log written",
                   "snapshot written", "type !sed -n 2,3p .pi-agent/pi-debug.log; tail -n 3 .pi-agent/pi-debug.log | cut -c1-50",
                   "send enter", r"wait Total lines(?s:.*)role.:.assistant", "snapshot log", *EXIT], size="100x40")
# /export <file>.jsonl writes the session's branch after a fresh header.
case("cmd-export", [STARTED, "type say hi", "send enter", REPLY, "type /export out/s.jsonl", "send enter",
                    "wait Session exported to", "snapshot exported",
                    """type !grep -o '"type":"[a-zA-Z_]*"' out/s.jsonl | tr '\\n' ' '""", "send enter",
                    r'wait "type":"session" "type"', "snapshot types",
                    "type /export 'a b.jsonl' extra", "send enter", r"wait exported to: .*a b\.jsonl", "snapshot quoted", *EXIT],
     size="100x40")

# /clone: a new session from the branch up to the leaf (`fork(leafId, {position: "at"})`). The entry types of a file,
# one word each.
def types(f):
    return f"type !grep -o '^{{\"type\":\"[a-z_]*' {f} | cut -c10- | paste -sd' ' -"
CLONED = r"wait (?s:fake reply [0-9a-f]{12}\s*Cloned to new session)"
# In memory: a fresh session clones its model and thinking entries, and the new runtime records them again.
case("cmd-clone", [STARTED, "type /clone", "send enter", "wait Cloned to new session", "snapshot empty",
                   "type /export a.jsonl", "send enter", r"wait exported to: .*a\.jsonl", types("a.jsonl"), "send enter",
                   "wait session model_change thinking_level_change model_change", "snapshot empty-types",
                   "type say hi", "send enter", REPLY, "type /clone", "send enter", CLONED, "snapshot cloned",
                   "type /export b.jsonl", "send enter", r"wait exported to: .*b\.jsonl", types("b.jsonl"), "send enter",
                   r"wait session model_change(?: [a-z_]+)* message message", "snapshot types", *EXIT], size="100x50")
# A saved session: not before its file exists; then a second file that names the first as its parent.
case("cmd-clone-saved", [STARTED, "type /clone", "send enter", "wait has not been saved yet", "snapshot unsaved",
                         "type say hi", "send enter", REPLY, "type /clone", "send enter", CLONED, "snapshot cloned",
                         "type !ls .pi-agent/sessions/*/ | wc -l | tr -d ' '; grep -rl parentSession .pi-agent/sessions | "
                         "wc -l | tr -d ' '; echo done-$((1+1))", "send enter", "wait done-2", "snapshot files",
                         *EXIT], session=(), size="160x50")
# A resumed session's transcript is drawn again from the clone.
case("cmd-clone-resumed", [r"wait fake reply 88579677fae7", "type /clone", "send enter",
                           r"wait (?s:fake reply 88579677fae7\s*Cloned to new session)", "snapshot cloned",
                           "type !ls | paste -sd' ' -; echo done-$((1+1))", "send enter", "wait done-2", "snapshot files",
                           *EXIT], session=("--session", "saved.jsonl"), files={"saved.jsonl": SAVED + NAMED},
     size="100x50")

# /fork: a picker of the user messages; the new session ends before the chosen one, whose text goes in the editor.
SECOND = r"wait (?s:second.*fake reply [0-9a-f]{12})"
case("cmd-fork", [STARTED, "type /fork", "send enter", "wait No messages to fork from", "snapshot none",
                  "type first", "send enter", REPLY, "type second", "send enter", SECOND, "type /fork", "send enter",
                  "wait Fork from Message", "snapshot picker", "send esc", "wait not Fork from Message",
                  "snapshot cancelled", "type /fork", "send enter", "wait Fork from Message", "send up",
                  "wait › first", "snapshot up", "send enter", "wait Forked to new session", "snapshot forked",
                  "send ctrl+c", "type /export f.jsonl", "send enter", r"wait exported to: .*f\.jsonl",
                  types("f.jsonl"), "send enter", r"wait (?m)session model_change thinking_level_change message\s*$",
                  "snapshot types", *EXIT], size="100x50")
case("cmd-fork-saved", [STARTED, "type say hi", "send enter", REPLY, "type second", "send enter", SECOND,
                        "type /fork", "send enter", "wait Fork from Message", "send enter",
                        "wait Forked to new session", "snapshot forked", "send ctrl+c",
                        "type !ls .pi-agent/sessions/*/ | wc -l | tr -d ' '; grep -rl parentSession .pi-agent/sessions | "
                        "wc -l | tr -d ' '; echo done-$((1+1))", "send enter", "wait done-2", "snapshot files",
                        *EXIT], session=(), size="160x50")

# /trust: the saved decision, then the project or its parent folder saved in the agent dir's trust.json.
TRUST_FILE = "type !cat .pi-agent/trust.json; echo done-$((1+1))"
case("cmd-trust", [STARTED, "type /trust", "send enter", "wait Project trust", "snapshot picker", "send enter",
                   "wait Saved trust decision: trusted", "snapshot saved", TRUST_FILE, "send enter", "wait done-2",
                   "type /trust", "send enter", r"wait Saved decision: trusted \(", "send down", "snapshot again",
                   "send enter", "wait Restart pi(?s:.*)Restart pi", "type !cat .pi-agent/trust.json; echo done-$((2+1))",
                   "send enter", "wait done-3", "type /trust", "send enter", "wait inherited from", "snapshot inherited",
                   "send esc", "wait not Project trust", "snapshot cancelled", *EXIT], size="120x50")


# /logout: the stored credentials in a picker that filters as you type, each removal, then nothing left to remove.
AUTH = {".pi-agent/auth.json": '{"fake": {"type": "api_key", "key": "stored-key"}, '
                               '"anthropic": {"type": "api_key", "key": "sk-ant-stored"}}'}
case("cmd-logout", [STARTED, "type /logout", "send enter", "wait Select provider to logout", "snapshot picker",
                    "type fak", "wait → fake ✓", "snapshot filtered", "send enter",
                    "wait Removed stored API key", "snapshot removed", "type !cat .pi-agent/auth.json; echo done-$((1+1))",
                    "send enter", "wait done-2", "type /logout", "send enter", "wait Select provider to logout",
                    "send enter", "wait Removed stored API key(?s:.*)Removed stored API key", "snapshot both",
                    "type /logout", "send enter", "wait No stored credentials", "snapshot none",
                    "type say hi", "send enter", REPLY, "snapshot reply", *EXIT], size="100x50", files=AUTH)

# /import (a saved session: in memory the original crashes on `mkdir ''`): usage, a Yes/No confirm (No cancels), a missing file, then the import: a copy in the session dir, its
# transcript drawn, and the next prompt in it.
CONFIRM = "wait (?m)^ → Yes"
case("cmd-import", [STARTED, "type /import", "send enter", "wait Usage: /import", "snapshot usage",
                    "type /import saved.jsonl", "send enter", CONFIRM, "snapshot confirm", "send down", "wait → No",
                    "send enter", "wait Import cancelled", "snapshot cancelled",
                    "type /import missing.jsonl", "send enter", CONFIRM, "send enter", "wait Failed to import",
                    "snapshot missing", "type /import saved.jsonl", "send enter", CONFIRM, "send enter",
                    "wait Session imported from", "snapshot imported",
                    "type !ls .pi-agent/sessions/*/; echo done-$((1+1))", "send enter", "wait done-2",
                    "type and again", "send enter", r"wait (?s:fake reply 88579677fae7.*fake reply [0-9a-f]{12})",
                    "snapshot reply", *EXIT], files={"saved.jsonl": SAVED + NAMED}, size="160x50", session=())

# /model: the picker (current model first), a switch (the footer and thinking level follow, and the next reply comes
# from it), `/model <ref>` through its completion menu (Enter accepts, Enter again matches exactly), a search with no
# match (the picker, filtered), and Ctrl+S saving the default.
case("cmd-model", [STARTED, "type /model", "send enter", "wait Model Name:", "quiet 300", "snapshot picker",
                   "send down", "wait Model Name: Fake Two", "snapshot moved", "send enter", "wait Model: fake-2",
                   "snapshot switched", "type say hi", "send enter", REPLY, "snapshot reply",
                   "type /model fake/fake-1", "wait (?m)^→ fake-1", "snapshot completions", "send enter",
                   "quiet 200", "send enter", "wait Model: fake-1", "snapshot exact",
                   "type /model zzz", "send enter", "wait No matching models", "quiet 300", "snapshot search",
                   "send esc", "wait not No matching", "type /model", "send enter", "wait Model Name:", "send down",
                   "send ctrl+s", "wait Default model: fake/fake-2", "snapshot default",
                   "type !cat .pi-agent/settings.json; echo done-$((1+1))", "send enter", "wait done-2",
                   "snapshot settings", *EXIT], size="100x50")

# /settings: the list (values, the selected one's description), a page down, a search, values cycled with Enter
# (written to the settings file; editor padding shows at once), and the TUI mode switched from the list.
SETTINGS_FILE = "type !cat .pi-agent/settings.json; echo done-$((1+1))"
case("cmd-settings", [STARTED, "type /settings", "send enter", "wait Type to search", "snapshot view",
                      "send pagedown", r"wait → Steering mode", "snapshot paged", "type quiet",
                      r"wait → Quiet startup", "snapshot search", "send enter", r"wait → Quiet startup\s+true",
                      "snapshot changed", "send esc", "wait not Type to search",
                      "type /settings", "send enter", "wait Type to search", "type editor pad",
                      r"wait → Editor padding", "send enter", r"wait → Editor padding\s+1", "send esc",
                      "wait not Type to search", "type /settings", "send enter", "wait Type to search",
                      "type clear on", r"wait → Clear on shrink", "send enter", r"wait → Clear on shrink\s+true",
                      "send esc", "wait not Type to search", "snapshot padded", SETTINGS_FILE, "send enter",
                      "wait done-2", "snapshot settings", "type /settings", "send enter", "wait Type to search",
                      "type tui mode", r"wait → TUI mode", "send enter", "wait TUI mode: ", "quiet 300",
                      "snapshot switched", "send esc", "wait not Type to search", *EXIT], size="100x50")

# /settings changes that act on the session: steering and follow-up mode "all" (both steering messages queued during
# the sleep go in one turn), auto-compact off (the footer loses "(auto)"), and the double-Escape action; then the file.
def SET(search, label, value):
    return ["type /settings", "send enter", "wait Type to search", f"type {search}", f"wait → {label}", "send enter",
            rf"wait → {label}\s+{value}", "send esc", "wait not Type to search"]
case("cmd-settings-session", [STARTED, *SET("steering", "Steering mode", "all"),
                              *SET("follow-up", "Follow-up mode", "all"), *SET("auto-compact", "Auto-compact", "false"),
                              *SET("double", "Double-escape action", "fork"), "snapshot footer", *SLEEP,
                              "type one", "send enter", "see Steering: one", "type two", "send enter",
                              "see Steering: two", r"wait \n two(?s:.*)fake reply [0-9a-f]{12}", "quiet 300",
                              "snapshot reply", SETTINGS_FILE, "send enter", "wait done-2", "snapshot settings",
                              *EXIT], size="100x50")

# /reload with nothing changed on disk: the chat drawn again from the session (the /session output is not in it), the
# notice, and the next prompt; while a reply streams it waits.
case("cmd-reload", [STARTED, "type say hi", "send enter", REPLY, "type /session", "send enter", "wait Cache Warming",
                    "type /reload", "send enter", "wait Reloaded keybindings", "snapshot reloaded",
                    "type and again", "send enter", r"wait (?s:Reloaded keybindings.*fake reply [0-9a-f]{12})",
                    "snapshot reply", *EXIT], size="100x50")
# Ctrl+P cycles the available models; /scoped-models: a toggle (the unsaved mark), Ctrl+S saving the selection, clear,
# the provider toggle, a scope of one model; /model then opens on that scope (Tab shows all), and Ctrl+P stays in it.
case("cmd-scoped-models", [STARTED, "send ctrl+p", "wait Switched to Fake Two", "snapshot cycled", "send ctrl+p",
                           "wait Switched to Fake 1", "type /scoped-models", "send enter", "wait Model Configuration",
                           "quiet 300", "snapshot picker", "send down", "send enter", "wait 1/2 enabled",
                           "snapshot toggled", "send ctrl+s", "wait Model selection saved", "snapshot saved",
                           "send ctrl+x", "wait 0/2 enabled", "send ctrl+p", "wait all enabled", "snapshot provider",
                           "send enter", "wait 1/2 enabled", "send esc", "wait not Model Configuration",
                           "type /model", "send enter", "wait Scope:", "quiet 300", "snapshot model-scoped",
                           "send tab", "quiet 300", "snapshot model-all", "send esc", "wait not Scope:",
                           "send ctrl+p", "wait Only one model in scope", "snapshot one",
                           SETTINGS_FILE, "send enter", "wait done-2", "snapshot settings", *EXIT], size="100x50")
# /resume: a named session and a second one; the list (newest first, the current one marked), the named filter, the
# sort modes, a search, all folders, delete refused for the current session and cancelled for another (nothing is
# deleted: `trash` would reach the real Trash), a rename, then the named session resumed and a prompt in it.
case("cmd-resume", [STARTED, "type say hi", "send enter", REPLY, "type /name first chat", "send enter",
                    "wait Session name set", "type /new", "send enter", "wait New session started", "type second",
                    "send enter", REPLY, "type /resume", "send enter", r"wait Resume Session \(Current Folder\)",
                    "wait first chat", "quiet 300", "snapshot list", "send ctrl+n", "wait Name: Named", "snapshot named",
                    "send ctrl+n", "send ctrl+s", "wait Sort: Recent", "send ctrl+s", "wait Sort: Fuzzy",
                    "type hi", "wait (?m)^› first chat", "snapshot search", "send backspace backspace", "send ctrl+s",
                    "wait Sort: Threaded", "send tab", "wait Resume Session \\(All\\)", "quiet 300", "snapshot all",
                    "send tab", "wait Current Folder\\)", "send ctrl+d", "wait Cannot delete", "snapshot current",
                    "send down", "send ctrl+d", "wait Delete session\\?", "snapshot confirm", "send esc",
                    "wait not Delete session", "send ctrl+r", "wait Rename Session", "snapshot rename", "type !",
                    "send enter", "wait !first chat", "snapshot renamed", "send enter", "wait Resumed session",
                    "snapshot resumed", "type and again", "send enter",
                    r"wait (?s:Resumed session.*fake reply [0-9a-f]{12})", "snapshot reply", *EXIT],
     session=(), size="120x50")
# /tree: the entries with the path to the leaf marked; Enter on the leaf, then on the second prompt (Escape at the
# summary question reopens the tree on it; "No summary" moves there and puts its text in the editor), a prompt that
# starts a branch, then a label, the labelled-only and user-only filters and a search.
case("cmd-tree", [STARTED, "type first", "send enter", REPLY, "type second", "send enter", SECOND,
                  "type /tree", "send enter", "wait Session Tree", "quiet 300", "snapshot tree", "send enter",
                  "wait Already at this point", "type /tree", "send enter", "wait Session Tree", "send up",
                  "send enter", "wait Summarize branch", "snapshot prompt", "send esc", "wait Session Tree",
                  "quiet 300", "snapshot reselected", "send enter", "wait Summarize branch", "send enter",
                  "wait Navigated to selected point", "snapshot navigated", "send ctrl+c", "type branch two",
                  "send enter", r"wait (?s:branch two.*fake reply [0-9a-f]{12})", "snapshot reply",
                  "type /tree", "send enter", "wait Session Tree", "quiet 300", "snapshot branched",
                  "type L", r"wait Label \(empty", "type mark", "send enter", r"wait \[mark\]",
                  "snapshot labeled", "send ctrl+l", r"wait \[labeled\]", "snapshot labeled-only", "send ctrl+u",
                  r"wait \[user\]", "type second", "wait Type to search: second", "snapshot search", "send esc",
                  "wait not search: second", "send esc", "wait not Session Tree", *EXIT], size="100x50")
# /compact: too small first, then "say hi" and a pasted message of about 20k tokens (`keepRecentTokens`), so the first
# turn is summarized (one summary request) and the paste kept; the summary row, the billed notice, and a prompt after.
BIG = " ".join(f"word{i % 100:02d}" for i in range(13700))
case("cmd-compact", [STARTED, "type /compact", "send enter", "wait Nothing to compact", "snapshot small",
                     "type say hi", "send enter", REPLY, "paste " + BIG, r"wait \[paste #", "send enter",
                     "wait ↑200 ", "type /compact", "send enter",
                     r"wait \[compaction\]", "quiet 300", "snapshot compacted", "type and again", "send enter",
                     r"wait (?s:and again.*fake reply [0-9a-f]{12})", "snapshot reply", *EXIT], size="100x50")
# /export to HTML: in memory it cannot; a saved session is written next to the cwd as pi-session-<file>.html. The
# check prints the page without its session data (hashed), the session data's keys, and the data with ids, times and
# the reply's duration removed (hashed; the duration's length varies, so the file size is not compared).
HTML_CHECK = ("type !f=$(ls pi-session-*.html); grep -v 'id=\"session-data\"' $f | shasum | "
              "cut -c1-12; grep -o 'application/json\">[^<]*' $f | cut -d'>' -f2 | base64 -d > d.json; "
              "python3 -c 'import json; d=json.load(open(\"d.json\")); print(list(d), len(d[\"entries\"]), "
              "[t[\"name\"] for t in d.get(\"tools\") or []], len(d.get(\"systemPrompt\") or \"\"))'; "
              "sed -E 's/\"(id|parentId|leafId|timestamp|cwd|durationMs)\":(\"[^\"]*\"|[0-9]+)//g' d.json | shasum | "
              "cut -c1-12; echo done-$((1+1))")
case("cmd-export-html", [STARTED, "type /export", "send enter", "wait Failed to export", "snapshot memory",
                         *EXIT], size="100x50")
case("cmd-export-html-saved", [STARTED, "type say hi", "send enter", REPLY, "type /export", "send enter",
                               "wait Session exported to:", "snapshot exported", HTML_CHECK, "send enter",
                               "wait done-2", "snapshot check", *EXIT], session=(), size="140x50")
# /bug: cancelled at the description; Upload Report offline (the harness sets PI_OFFLINE); Export as Zip with the
# transcript (a saved session) and without it (no summary). The check lists the archive's entries and prints the files
# with ids, times, the runtime, the user agent and the opt-in variable removed (hashed).
BUG_CHECK_PY = r'''import glob, hashlib, re, zipfile
z = zipfile.ZipFile(glob.glob("pi-bug-report-*.zip")[0])
print([(i.filename, i.compress_type, i.flag_bits) for i in z.infolist()])
for name in z.namelist():
    t = z.read(name).decode()
    t = re.sub(r'"(id|parentId|leafId|sessionId|timestamp|createdAt|cwd|durationMs|runtime|userAgent)": ?("[^"]*"|[0-9.]+)', "", t)
    t = re.sub(r'\s*"PI_RUST_TUI",', "", t)
    print(name, len(t.splitlines()), hashlib.sha1(t.encode()).hexdigest()[:12])
print("done-" + str(1 + 1))
'''
BUG_STEPS = ["type /bug", "send enter", "wait Report a bug"]
case("cmd-bug", [STARTED, *BUG_STEPS, "snapshot form", "send esc", "wait Bug report cancelled", "snapshot cancelled",
                 *EXIT], size="100x40")
case("cmd-bug-offline", [STARTED, "type /bug it broke", "send enter", "wait Report a bug", "snapshot hint",
                         "send enter", "wait Include the session transcript", "snapshot transcript", "send enter",
                         "wait Upload Report", "snapshot delivery", "send enter", "wait requires online mode",
                         "snapshot offline", *EXIT], size="100x40")
case("cmd-bug-zip", [STARTED, "type say hi", "send enter", REPLY, *BUG_STEPS, "type wrong output", "send enter",
                     "wait Include the session transcript", "send enter", "wait Upload Report", "send down enter",
                     "wait Bug report exported to:", "snapshot exported", "type !python3 check.py", "send enter",
                     "wait done-2", "snapshot check", *EXIT],
     session=(), size="140x50", files={"check.py": BUG_CHECK_PY})
case("cmd-bug-zip-plain", [STARTED, *BUG_STEPS, "send enter", "wait Include the session transcript", "send down enter",
                           "wait Attach a summary", "snapshot summary", "send down enter", "wait Upload Report",
                           "snapshot delivery", "send down enter", "wait Bug report exported to:", "snapshot exported",
                           "type !python3 check.py", "send enter", "wait done-2", "snapshot check", *EXIT],
     size="140x50", files={"check.py": BUG_CHECK_PY})
# /bug with a summary instead of the transcript: the summary request goes to the fake provider (its reply hashes the
# request, so summary.md's hash covers the prompt). Escape during the summary is not recorded: the loader's spinner
# never lets the output go quiet.
case("cmd-bug-summary", [STARTED, "type say hi", "send enter", REPLY, *BUG_STEPS, "type wrong output", "send enter",
                         "wait Include the session transcript", "send down enter", "wait Attach a summary",
                         "send enter", "wait Upload Report", "snapshot delivery", "send down enter",
                         "wait Bug report exported to:", "snapshot exported", "type !python3 check.py", "send enter",
                         "wait done-2", "snapshot check", *EXIT],
     size="140x50", files={"check.py": BUG_CHECK_PY})
case("busy-reload",[STARTED, "type HOLD say hi", "send enter", "see fake reply", "type /reload", "send enter",
                     "see Wait for the current response", "send esc", "wait not Working", "snapshot waited", *EXIT])

def toml_value(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{json.dumps(k)} = {toml_value(x)}" for k, x in v.items()) + " }"
    if isinstance(v, list):
        return "[\n" + "".join(f"  {toml_value(x)},\n" for x in v) + "]" if len(v) > 3 else "[" + ", ".join(map(toml_value, v)) + "]"
    return json.dumps(v, ensure_ascii=False)  # a JSON string is a valid TOML basic string


for old in CASES.glob("*.toml"):
    old.unlink()
for old in CASES.glob("*.in"):
    shutil.rmtree(old)
for name, c in cases.items():
    extra = c.pop("files", {})
    (CASES / f"{name}.toml").write_text("".join(f"{k} = {toml_value(v)}\n" for k, v in c.items()))
    files = {**PROJECT, ".pi-agent/models.json": FAKE_MODELS, **extra}
    for path, text in files.items():
        p = CASES / f"{name}.in" / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
print(len(cases), "cases")
