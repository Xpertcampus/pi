#!/usr/bin/env python3
"""TUI snapshot harness (rust/research/tui.md section 6). Run through `record` / `replay`, which wrap rust/pi-env.sh.

python3 harness.py record <case|all>
python3 harness.py replay [--build <cmd>] <case|all>
"""
import base64, difflib, fcntl, json, os, pty, re, select, shutil, signal, struct, subprocess, sys, termios, time, tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CASES = ROOT / "rust/tui-cases"
ORIGINAL = "node packages/coding-agent/dist/cli.js"
VERSION = json.loads((ROOT / "packages/coding-agent/package.json").read_text())["version"]
# Fixed run dir: pi-env.sh's lock serializes runs. HOME is its realpath, so the cwd under it shows as `~/proj`.
RUN = Path("/tmp/pi-tui")
QUIET_MS = 200  # after every wait: longer than the 100 ms colour timeout and 150 ms fragment timeout, under 500 ms double-key windows
TIMEOUT_S = 10
# Terminal-identity variables (tui.md section 3); pi-env.sh starts from `env -i`, this is belt and braces.
IDENTITY = ["TERM_PROGRAM", "TERM_PROGRAM_VERSION", "TERMINAL_EMULATOR", "COLORTERM", "TMUX", "STY", "ZELLIJ",
            "KITTY_WINDOW_ID", "GHOSTTY_RESOURCES_DIR", "WEZTERM_PANE", "ITERM_SESSION_ID", "WT_SESSION",
            "ALACRITTY_WINDOW_ID", "ORCA_IMAGE_PROTOCOL", "PI_HYPERLINKS", "PI_IMAGE_PROTOCOL", "PI_TRUE_COLOR",
            "SSH_CONNECTION", "SSH_TTY", "TERMUX_VERSION", "COLORFGBG", "OSC7577_TOKEN", "PI_PROGRAM_STATUS",
            "PI_TUI_ESC_TIMEOUT", "PI_TUI_WRITE_LOG", "PI_TUI_DEBUG", "PI_TUI_DEBUG_REDRAW", "COLUMNS", "LINES",
            "FORCE_COLOR", "NO_COLOR", "CI"]

# --- the terminal's side: query answers per profile ------------------------------------------------------------
QUERY = re.compile(rb"\x1b\[\?u|\x1b\](1[01]);\?(?:\x07|\x1b\\)|\x1b\]4;(\d+);\?(?:\x07|\x1b\\)|\x1b\[0?c|\x1b\[16t")
FG, BG = b"rgb:d0d0/d0d0/d0d0", b"rgb:1c1c/1c1c/1c1c"
PALETTE = ["000000", "cd0000", "00cd00", "cdcd00", "0000ee", "cd00cd", "00cdcd", "e5e5e5",
           "7f7f7f", "ff0000", "00ff00", "ffff00", "5c5cff", "ff00ff", "00ffff", "ffffff"]  # xterm's defaults


def answer(profile, m):
    s = m.group(0)
    if profile == "silent":
        return b""
    if s == b"\x1b[?u":
        return b"\x1b[?7u" if profile == "kitty" else b""
    if m.group(1):
        return b"\x1b]%s;%s\x07" % (m.group(1), FG if m.group(1) == b"10" else BG)
    if m.group(2):
        h = PALETTE[int(m.group(2))]
        return b"\x1b]4;%s;rgb:%s%s/%s%s/%s%s\x07" % (m.group(2), *(h[i:i + 2].encode() for i in (0, 0, 2, 2, 4, 4)))
    if s.endswith(b"c"):
        return b"\x1b[?62;22c"
    return b"\x1b[6;18;9t"  # cell size 18x9 px


# --- keys: one write per key; legacy bytes, Kitty CSI-u where flags 7 change them ------------------------------
LEGACY = {"enter": b"\r", "tab": b"\t", "shift+tab": b"\x1b[Z", "backspace": b"\x7f", "esc": b"\x1b", "space": b" ",
          "up": b"\x1b[A", "down": b"\x1b[B", "right": b"\x1b[C", "left": b"\x1b[D", "home": b"\x1b[H",
          "end": b"\x1b[F", "delete": b"\x1b[3~", "pageup": b"\x1b[5~", "pagedown": b"\x1b[6~",
          "shift+enter": b"\x1b[27;2;13~",  # shift+enter as xterm's modifyOtherKeys 2, which pi turns on
          "alt+enter": b"\x1b\r", "alt+up": b"\x1b[1;3A"}


def key_bytes(profile, name):
    kitty = profile == "kitty"
    if kitty and name == "esc":
        return b"\x1b[27u"
    if kitty and name in ("shift+enter", "alt+enter"):
        return b"\x1b[13;%du" % (2 if name == "shift+enter" else 3)
    mod, _, k = name.rpartition("+")
    if len(k) == 1 and mod in ("ctrl", "alt"):
        if kitty:
            return b"\x1b[%d;%du" % (ord(k), 5 if mod == "ctrl" else 3)
        return bytes([ord(k) & 0x1f]) if mod == "ctrl" else b"\x1b" + k.encode()
    if name in LEGACY:
        return LEGACY[name]
    raise ValueError(f"unknown key {name!r}")


# --- normalization (README lists every rule) ----------------------------------------------------------------------
def normalizer():
    run = str(RUN.resolve())
    rules = [(re.escape(run), "<RUN>"), (re.escape(str(RUN)), "<RUN>"), (re.escape(str(ROOT)), "<ROOT>"),
             (r"/(?:private/)?(?:var|tmp)/[^\s\"'\\\x1b\x07]*", "<TMP>"),
             (r"\b\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z", "<DATE>"),
             (r"\b\d{4}-\d{2}-\d{2}(?:[T ][\d:.]+Z?)?", "<DATE>"),
             (r"(?<![0-9a-f])[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![0-9a-f])", "<UUID>"),
             (r"\bTook [1-9]\d*\.\ds\b", "Took <N>s"),
             (r"(?<![\d.])" + re.escape(VERSION) + r"(?![\d.])", "<VERSION>"),
             (r"(\x1b_G[^\x1b]*?\bi=)\d+", r"\1<ID>")]
    rules = [(re.compile(p), r) for p, r in rules]

    def norm(text):
        for p, r in rules:
            text = p.sub(r, text)
        return text
    return norm


norm = normalizer()


def vis(text):
    """Control characters made visible, so the files are plain text."""
    out = []
    for ch in text:
        o = ord(ch)
        out.append("\\e" if o == 27 else "\\\\" if ch == "\\" else f"\\x{o:02x}" if o < 32 or o == 127 else ch)
    return "".join(out)


SEQ = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[P_^][^\x1b]*\x1b\\|\x1b[^\[\]P_^]")
FRAME_ONLY = re.compile(r"\x1b\[[\d;:]*[mABCDEFGHJKfd]$|\x1b\[\?25[hl]$|\x1b\]8;")


def controls(stream):
    """Control sequences outside synchronized frames, minus drawing (SGR, moves, erases, cursor show/hide, OSC 8)."""
    out, in_frame = [], False
    for m in SEQ.finditer(stream):
        s = m.group(0)
        if s in ("\x1b[?2026h", "\x1b[?2026l"):
            in_frame = s.endswith("h")
        elif not in_frame and not FRAME_ONLY.match(s):
            out.append(vis(s))
    return out


# --- one run of a case ---------------------------------------------------------------------------------------------
class CaseError(Exception):
    pass


class Run:
    def __init__(self, name, case, command):
        self.profile = case.get("profile", "kitty")
        self.timeout = case.get("timeout", TIMEOUT_S)
        cols, rows = map(int, case.get("size", "100x30").split("x"))
        shutil.rmtree(RUN, ignore_errors=True)
        home = RUN.resolve() / "home"
        proj = home / "proj"
        fixture = CASES / f"{name}.in"
        if fixture.is_dir():
            shutil.copytree(fixture, proj, symlinks=True)
        else:
            proj.mkdir(parents=True)
        (RUN / "bin").mkdir()
        os.symlink(shutil.which("node"), RUN / "bin/node")  # a fixed PATH: node only, so fd/rg are missing everywhere
        env = {k: v for k, v in os.environ.items() if k not in IDENTITY}
        env.update(TERM="xterm-256color", LANG="C.UTF-8", PATH=f"{RUN.resolve()}/bin:/usr/bin:/bin", HOME=str(home))
        env.update(case.get("env", {}))
        # Words of the command are repo-relative paths or programs on the fixed PATH; case args are passed as is.
        words = [str(ROOT / w) if (ROOT / w).is_file() else w for w in command.split()]
        words[0] = shutil.which(words[0], path=env["PATH"]) or words[0]
        argv = words + case.get("args", [])
        self.screen = subprocess.Popen(["node", str(Path(__file__).with_name("screen.mjs")), str(cols), str(rows)],
                                       stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            try:
                os.chdir(proj)
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)  # never run the harness on in the child
        self.raw, self.tail, self.eof, self.last_out = bytearray(), b"", False, time.monotonic()
        self.status = None
        self.snaps, self.cuts = [], []  # snapshot texts; raw offsets where each snapshot was taken

    def ask(self, req):
        self.screen.stdin.write(json.dumps(req) + "\n")
        self.screen.stdin.flush()
        return json.loads(self.screen.stdout.readline())

    def pump(self, seconds, done=lambda: False):
        """Reads output for up to `seconds`, answering queries; returns True as soon as done() holds."""
        end = time.monotonic() + seconds
        while not done():
            left = end - time.monotonic()
            if left <= 0 or self.eof:
                return done()
            if not select.select([self.fd], [], [], min(left, 0.01))[0]:  # short, so time-based done() is seen
                continue
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if not data:
                self.eof = True
                continue
            self.last_out = time.monotonic()
            self.raw += data
            buf = self.tail + data
            end_of_match = 0
            for m in QUERY.finditer(buf):
                if reply := answer(self.profile, m):
                    os.write(self.fd, reply)
                end_of_match = m.end()
            self.tail = buf[end_of_match:][-32:]  # rolling: a query split across reads is still seen
            self.ask({"w": base64.b64encode(data).decode()})
        return True

    def quiet(self, ms):
        start = time.monotonic()  # silence counts from now, not from output before the step
        ok = self.pump(self.timeout, lambda: time.monotonic() - max(self.last_out, start) >= ms / 1000)
        if not ok and not self.eof:
            raise CaseError(f"output never quiet for {ms} ms")

    def predicate(self, spec):
        neg = spec.startswith("not ")
        spec = spec[4:] if neg else spec
        if m := re.fullmatch(r"cursor (\d+),(\d+)", spec):
            want = [int(m.group(1)), int(m.group(2))]
            test = lambda s: s["cursor"] == want
        elif m := re.fullmatch(r"row (\d+) (.*)", spec):
            n, rx = int(m.group(1)), re.compile(m.group(2))
            test = lambda s: bool(rx.search(s["rows"][n - 1]))
        else:
            rx = re.compile(spec, re.M)
            test = lambda s: bool(rx.search("\n".join(s["rows"])))
        return lambda: test(self.ask({"text": 1})) != neg

    def send(self, data, gap_ms):
        os.write(self.fd, data)
        self.pump(gap_ms / 1000)

    def step(self, step):
        cmd, _, rest = step.partition(" ")
        if cmd == "wait":
            if not self.pump(self.timeout, self.predicate(rest)):
                raise CaseError(f"timed out: {step!r}\n" + "\n".join(self.ask({"text": 1})["rows"]))
            self.quiet(QUIET_MS)
        elif cmd == "see":  # as wait, without the quiet: for a screen with a running spinner
            if not self.pump(self.timeout, self.predicate(rest)):
                raise CaseError(f"timed out: {step!r}\n" + "\n".join(self.ask({"text": 1})["rows"]))
        elif cmd == "quiet":
            self.quiet(int(rest))
        elif cmd == "send":  # named keys; a lone ESC gets 60 ms so the next key is not read as Alt+key
            for name in rest.split():
                data = key_bytes(self.profile, name)
                self.send(data, 60 if data == b"\x1b" else 30)
        elif cmd == "type":  # text, one code point per write
            for ch in rest:
                self.send(ch.encode(), 30)
        elif cmd == "paste":
            self.send(b"\x1b[200~" + rest.encode() + b"\x1b[201~", 30)
        elif cmd == "resize":
            cols, rows = map(int, rest.split("x"))
            self.ask({"resize": [cols, rows]})
            fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))  # sends SIGWINCH
        elif cmd == "snapshot":
            self.snaps.append(format_snapshot(rest, self.ask({"snap": 1})))
            self.cuts.append((rest, len(self.raw)))
        elif cmd == "signal":
            try:
                pgrp = os.tcgetpgrp(self.fd)  # what a terminal signals: the foreground process group
            except OSError:
                pgrp = self.pid
            os.killpg(pgrp, getattr(signal, "SIG" + rest))
        elif cmd == "expect-exit":
            self.pump(self.timeout, lambda: self.eof)
            code = self.wait(self.timeout)
            if code != int(rest):
                raise CaseError(f"exit code {code}, expected {rest}")
        else:
            raise CaseError(f"unknown step {step!r}")

    def wait(self, seconds):
        end = time.monotonic() + seconds
        while self.status is None and time.monotonic() < end:
            pid, st = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = os.waitstatus_to_exitcode(st)
                self.status = 128 - self.status if self.status < 0 else self.status
            else:
                time.sleep(0.02)
        return self.status

    def close(self):
        if self.status is None:
            try:
                os.killpg(self.pid, signal.SIGKILL)
            except OSError:
                pass
            self.wait(5)
        os.close(self.fd)
        self.screen.stdin.close()
        self.screen.wait()

    def outputs(self):
        """Controls and bytes per segment, a segment ending at each snapshot (and at the end of the run)."""
        ctl, lines, start = [], [], 0
        for name, cut in self.cuts + [("<end>", len(self.raw))]:
            seg = norm(self.raw[start:cut].decode("utf-8", "replace").replace("\r\r\n", "\r\n"))
            ctl += [f"# until snapshot {name}"] + controls(seg)
            lines += [vis(f) for f in re.sub(r"(\n|\x1b\[\?2026l)", "\\1\0", seg).split("\0") if f]
            lines.append(f"# snapshot {name}")
            start = cut
        return {"screens": "".join(self.snaps), "controls": "\n".join(ctl) + "\n", "bytes": "\n".join(lines) + "\n"}


def format_snapshot(name, s):
    out = [f"# snapshot {name}", f"size {s['size']}", f"active {s['active']}",
           "cursor {} {} {}".format(*s["cursor"]), "modes " + " ".join(s["modes"]), "title " + vis(norm(s["title"])),
           "text"] + [f"{i + 1:3}|{vis(norm(r))}" for i, r in enumerate(s["rows"])] + ["attrs"] + s["attrs"]
    if s["active"] == "normal":
        out += [f"scrollback {len(s['scrollback'])}"] + [f"   |{vis(norm(r))}" for r in s["scrollback"]]
    return "\n".join(out) + "\n"


def run_case(name, command):
    case = tomllib.loads((CASES / f"{name}.toml").read_text())
    r = Run(name, case, command)
    try:
        for step in case["steps"]:
            t = time.monotonic()
            r.step(step)
            if os.environ.get("TUI_DEBUG"):
                print(f"  {time.monotonic() - t:6.2f}s {step}")
    finally:
        r.close()
    return case, r.outputs()


# --- record / replay -----------------------------------------------------------------------------------------------
def first_diff(a, b):
    return next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))


def compare(kind, want, got, known):
    """Mismatch reports for one file, skipping hunks listed in known-diffs."""
    w, g = want.splitlines(), got.splitlines()
    problems = []
    for op, i1, i2, j1, j2 in difflib.SequenceMatcher(None, w, g, autojunk=False).get_opcodes():
        if op == "equal" or any(k.get("file") == kind and k.get("expected") == w[i1:i2] and k.get("actual") == g[j1:j2]
                                for k in known):
            continue
        where = next((l for l in reversed(w[:i1 + 1]) if l.startswith("# ")), "")
        a, b = (w[i1] if i1 < i2 else "<nothing>"), (g[j1] if j1 < j2 else "<nothing>")
        problems.append(f"  {kind} line {i1 + 1} ({where[2:]}), col {first_diff(a, b) + 1}:\n"
                        f"    expected {a}\n    actual   {b}")
    return problems


def after_first_snapshot(text):
    i = text.find("\n# snapshot ")
    return text[i + 1:] if i >= 0 else text


def names(arg):
    return sorted(p.stem for p in CASES.glob("*.toml")) if arg == "all" else [arg]


def main(argv):
    mode, args = argv[0], argv[1:]
    command = ORIGINAL
    if args[:1] == ["--build"]:
        command, args = args[1], args[2:]
    if mode not in ("record", "replay") or len(args) != 1:
        sys.exit(__doc__)
    out_dir = ROOT / "rust/.pi-home/tui-actual"  # replay's actual files, for a closer look
    out_dir.mkdir(parents=True, exist_ok=True)
    failed, cases, t0 = [], names(args[0]), time.monotonic()
    for name in cases:
        t = time.monotonic()
        try:
            case, out = run_case(name, command)
        except Exception as e:  # CaseError, or a broken case file or screen helper
            failed.append(name)
            print(f"FAIL {name}: {e}")
            continue
        if mode == "record":
            for kind, text in out.items():
                (CASES / f"{name}.{kind}").write_text(text)
            print(f"recorded {name} ({time.monotonic() - t:.1f}s)")
            continue
        kd = CASES / f"{name}.known-diffs.jsonl"
        known = [json.loads(l) for l in kd.read_text().splitlines() if l.strip()] if kd.exists() else []
        problems = []
        for kind, text in out.items():
            (out_dir / f"{name}.{kind}").write_text(text)
            expected = CASES / f"{name}.{kind}"
            want = expected.read_text() if expected.exists() else f"<{expected.name} not recorded>\n"
            if kind != "bytes":
                problems += compare(kind, want, text, known)
                continue
            if case.get("deterministic"):
                # Startup frames race the colour replies (tui.md trap 11): bytes count from the first snapshot.
                want, text = after_first_snapshot(want), after_first_snapshot(text)
                problems += compare(kind, want, text, known)
            elif want != text:
                print(f"  note {name}: bytes differ (advisory), first at char {first_diff(want, text)}")
        if problems:
            failed.append(name)
            print(f"FAIL {name}\n" + "\n".join(problems))
        else:
            print(f"ok {name} ({time.monotonic() - t:.1f}s)")
    print(f"{len(cases) - len(failed)}/{len(cases)} passed in {time.monotonic() - t0:.1f}s")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
