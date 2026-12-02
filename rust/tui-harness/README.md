# TUI snapshot harness

Checks interactive `pi` on normalized screen snapshots (ADR-003, `rust/research/tui.md` section 6). It runs a case in a
pseudo-terminal, plays the terminal (answers pi's queries, sends keys), and at each checkpoint saves the screen as an
emulator sees it. `record` runs the original; `replay` runs the same steps against a build and diffs.

```sh
rust/tui-harness/record all                                    # or one case: record startup
rust/tui-harness/replay all                                    # against the original
cargo build --manifest-path rust/app/Cargo.toml
rust/tui-harness/replay --build rust/app/target/debug/pi all   # against the Rust front door
python3 rust/tui-harness/gen-cases.py                          # rewrite rust/tui-cases/*.toml and *.in/ from the list in it
python3 rust/tui-harness/test_harness.py                       # self-check of the parsing and diffing
```

`replay` prints one line per case, `N/M passed`, and for each mismatch the file, line, snapshot and first differing
column (expected and actual line). It exits 1 on any mismatch. The actual files are kept in `rust/.pi-home/tui-actual/`
until the next run. `replay all` takes about 32 s for 22 cases on an M-series Mac.

## Files

- `record`, `replay`: wrappers that run `harness.py` inside `rust/pi-env.sh` (fresh HOME, no inherited env, fake model
  server on 127.0.0.1:47811, one run at a time).
- `harness.py`: the driver (Python 3 stdlib: `pty`, `termios`, `fcntl`, `select`).
- `screen.mjs`: the screen model, `@xterm/headless` 5.5.0 resolved from `packages/tui` (pi-tui's own test emulator),
  fed over a JSON-lines pipe. The same pinned emulator is used for record and replay, so its quirks cancel out.
- `gen-cases.py`: writes the cases; it takes the fake model config (`FAKE_MODELS`) and project files from
  `rust/gen-inputs.py`.
- `rust/tui-cases/<name>.toml`, `<name>.in/` (the project dir; `.pi-agent/models.json` is the agent dir), and the
  recorded `<name>.screens`, `<name>.controls`, `<name>.bytes`. Optional `<name>.known-diffs.jsonl` (below).

## Running environment

Each case gets a fresh `/tmp/pi-tui/`: `HOME` is its realpath plus `/home`, the cwd is `$HOME/proj` (a copy of
`<name>.in/`, so the screen shows `~/proj` and the title `π - proj`), `PATH` is `/tmp/pi-tui/bin` (a `node` symlink)
plus `/usr/bin:/bin`, so `fd` and `rg` are missing everywhere and the same two startup warnings show. On top of
`pi-env.sh`: `TERM=xterm-256color`, `LANG=C.UTF-8`, `PI_CODING_AGENT_DIR=.pi-agent`, and none of the terminal-identity
variables of tui.md section 3 (no `COLORTERM`, `TERM_PROGRAM`, `TMUX`, `PI_PROGRAM_STATUS`, ...). The pty starts at the
case's size before pi runs.

The command is `node packages/coding-agent/dist/cli.js` (record, and replay by default) or `--build <cmd>`; a word of
the command that names a file in the repo is made absolute. The case's `args` follow it.

## Case file

```toml
args = ["--model", "fake/fake-1", "--no-session", "--tui-mode", "regular"]
size = "100x30"          # default
profile = "kitty"        # kitty (default) | legacy | silent
deterministic = false    # true: the raw byte stream must match too
timeout = 10             # seconds, per wait / quiet / exit (default 10)
env = { }                # extra environment
steps = ["wait fake-1$", "snapshot startup", "send ctrl+c ctrl+c", "expect-exit 0", "snapshot exit"]
```

Cases use `--no-session`: with a session, exit prints "To resume this session" with a time-based UUID.

### Steps

| Step | Meaning |
|---|---|
| `wait <regex>` | until the regex matches the screen text (rows joined by `\n`, `re.M`), then `quiet 200` |
| `wait row <n> <regex>` | until row n (1-based) matches |
| `wait cursor <row>,<col>` | until the cursor is there (1-based) |
| `wait not <predicate>` | until the predicate stops holding |
| `see <regex>` | as `wait`, without the `quiet 200`: for a screen with a running spinner (never snapshot then) |
| `quiet <ms>` | until no output for ms, counted from the start of the step |
| `send <key> ...` | named keys, one write each, 30 ms apart (60 ms after a lone ESC, past pi's 10 ms ESC timeout) |
| `type <text>` | the rest of the line, one code point per write, 30 ms apart |
| `paste <text>` | the rest of the line in one bracketed paste (TOML `\n` for newlines) |
| `resize <cols>x<rows>` | resizes the emulator, then `TIOCSWINSZ` on the master (SIGWINCH) |
| `snapshot <name>` | saves the screen state and cuts the control list there |
| `signal <NAME>` | sends SIG<NAME> to the pty's foreground process group, as a terminal does |
| `expect-exit <code>` | reads until EOF, then the exit code must match (a signal death is 128+n) |

Every wait and quiet fails the case after `timeout`; a `quiet` that never comes (a spinner) is a failure too. Snapshot
only after a wait, on a screen with no running spinner. The 200 ms after each wait is longer than pi's 100 ms colour
query timeout and 150 ms split-reply timeout, and shorter than the 500 ms double Ctrl+C/Esc windows, so `send ctrl+c
ctrl+c` (30 ms apart) is a double press.

Keys: `enter tab shift+tab backspace esc space up down left right home end delete pageup pagedown shift+enter`,
`ctrl+<letter>`, `alt+<letter>`. Legacy bytes by default; under `kitty`, `esc`, `shift+enter`, `ctrl+x` and `alt+x` are
CSI-u (`\e[27u`, `\e[13;2u`, `\e[<code>;5u`, `\e[<code>;3u`), press events only. Elsewhere `shift+enter` is xterm's
modifyOtherKeys form `\e[27;2;13~` (what a legacy terminal sends once pi turns `\e[>4;2m` on).

### Profiles

The harness answers each query in the order it appears, from a rolling buffer that spans reads:

| Query | kitty | legacy | silent |
|---|---|---|---|
| `\e[?u` (Kitty flags) | `\e[?7u` | none | none |
| `\e[c` (DA1) | `\e[?62;22c` | `\e[?62;22c` | none |
| `\e]10;?` / `\e]11;?` | `rgb:d0d0/d0d0/d0d0` / `rgb:1c1c/1c1c/1c1c` | same | none |
| `\e]4;n;?` | xterm's default 16 colours | same | none |
| `\e[16t` | `\e[6;18;9t` | same | none |

OSC 7501 is never answered and `PI_PROGRAM_STATUS` is not set, so the query shows in the controls and no status is
sent. No `?997` reports, focus or mouse events are sent.

## What is compared

- `.screens`, the gate. Per snapshot: size, active screen (`normal`/`alternate`), cursor row, column and visibility,
  modes (bracketed paste, mouse tracking and encoding, focus events, autowrap, app cursor/keypad, insert, origin), title,
  the text grid (right-trimmed rows), attribute runs per row (`start-end` cells: fg/bg as palette `pN` or `#rrggbb`,
  bold, dim, italic, underline, inverse, strike, blink, invisible, overline, OSC 8 link), and on the normal screen the
  scrollback text.
- `.controls`, the gate. The ordered escape sequences outside synchronized frames (`?2026h`...`?2026l`), with drawing
  removed (SGR, cursor moves and positioning, erases, `?25h/l`, OSC 8): mode set/reset, Kitty push/pop and query,
  modifyOtherKeys, DA1, colour queries, OSC 7501, title, and so on. Cut into segments at each snapshot. This covers
  the Kitty flag stack, modifyOtherKeys and `?2031`, which the emulator does not track.
- `.bytes`, advisory. The whole normalized output stream, escapes made visible, one line per `\n` or frame end, with a
  `# snapshot <name>` line where each snapshot was taken. It fails the case only with `deterministic = true` (startup,
  resize and slash cases: no spinner, keys sent after quiet), and then only from the first snapshot on: before it,
  whether the first frame is drawn before or after the colour replies arrive is a race (trap 11; seen once in four
  runs). Elsewhere the number of frames depends on timing (16 ms render throttle, the 80 ms spinner), so a
  difference is printed as a note.

### Normalization

Applied to the screen text, title, controls and bytes (not to attribute columns):

- the run dir (`/tmp/pi-tui` and its realpath) -> `<RUN>`; the repo root -> `<ROOT>`
- other temp paths (`/tmp/...`, `/private/var/...`) -> `<TMP>`
- dates `YYYY-MM-DD[THH:MM:SS.sssZ]`, and session file names' `YYYY-MM-DDTHH-MM-SS-sssZ` -> `<DATE>`
- UUIDs (session ids, time-based) -> `<UUID>` (ADR-003)
- a tool row's duration of a second or more, `Took 2.0s` -> `Took <N>s` (a command that sleeps)
- the pi version from `packages/coding-agent/package.json` (`1.7.0`) -> `<VERSION>`
- Kitty image ids `i=<n>` inside `\e_G` -> `i=<ID>`
- bytes and controls only: `\r\r\n` -> `\r\n` (the pty's ONLCR on libuv's raw mode; a `cfmakeraw` port sends `\r\n`)

The fake provider's `fake reply <hash>` is left as is: it hashes the request, so a change in what pi sends shows on
screen.

### Known diffs

`<name>.known-diffs.jsonl`, one entry per approved difference (only with the user's approval, as for app cases):
`{"file": "screens", "expected": ["<lines>"], "actual": ["<lines>"], "why": "..."}`. A diff hunk whose expected and actual
lines equal an entry is skipped.

## Limits

- One emulator: xterm.js 5.5 does not model synchronized output, the Kitty keyboard stack or modifyOtherKeys (those are
  in the controls), and its reflow on resize is its own. A Rust harness on `vt100` + `portable-pty` is the target.
- Scrollback is compared as text only, without attributes. Image cells are not decoded.
- Steps are timed by wall clock only through the 30 ms key gaps and the 200 ms quiet. A very loaded machine can stretch
  a double Ctrl+C past 500 ms or make a frame arrive after a quiet; rerun before suspecting the port.
- The fake provider's request dumps (`rust/.pi-home/requests`) are not stored per case; the reply hash on screen covers
  the request.
- `signal` reaches the whole foreground process group. The Rust front door then dies by the signal (143) while the
  original it runs shuts down gracefully (0): see `sigterm`.
- macOS only so far. Linux: the same code should work (`/tmp` is not a symlink; read EOF is `EIO`, handled). Windows:
  no `pty`/`termios`; it needs ConPTY (`portable-pty`), which re-renders the output, so only `.screens` can be compared
  there and `.controls`/`.bytes` would need their own recordings.
