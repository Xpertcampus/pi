# TUI research (ADR-003, ADR-006, ADR-013)

Primary sources only: `packages/tui/src` (pi-tui, the code to port line for line), `packages/coding-agent/src/modes/interactive`, and two pty runs of `node packages/coding-agent/dist/cli.js` on macOS arm64, Node v26.13.1 (2026-11-27). In this file "Observed" means seen in those runs (script: `/private/tmp/claude-501/-Users-ramakrishna-Developer-pi/eca5b882-e6d2-4685-998f-f942fdc77c24/scratchpad/tui-exp/run.py`, a 100x30 pty, `TERM=xterm-256color`). `tui.ts` = `packages/tui/src/tui.ts`, `main.ts` = `tui-main-screen.ts`, `alt.ts` = `tui-alt-screen.ts`, `term.ts` = `terminal.ts`, `im.ts` = `modes/interactive/interactive-mode.ts`.

## 1. Architecture

### Two renderers, one base
- `TuiBase` (tui.ts:595-1678) extends `Container` and holds what both renderers share: focus, the overlay stack, input routing, the render scheduler, terminal colour queries, the cell-size query and exit restore. `doRender()` is abstract (tui.ts:651).
- `TuiMainScreen` (main.ts:127-665), mode `regular`: draws into the main screen and its scrollback with relative cursor moves.
- `TuiAltScreen` (alt.ts:212-1815), mode `fullscreen`: alternate screen, absolute cursor moves, its own viewport with a `ScrollView`, mouse, selection, search and flashes.
- **The default is fullscreen** (`tuiMode: "fullscreen"`, `core/settings-defaults.ts:66`; `settings-manager.ts:1265-1267`). `--tui-mode regular|fullscreen` overrides it (`cli/args.ts:269-280`). `createInteractiveTui` picks the class (`modes/interactive/tui-renderer.ts:22-49`). `switchTuiMode` swaps renderers at run time and keeps one component tree (im.ts:1034-1087). The main-screen state is saved and restored across swaps (`captureRenderState`/`restoreRenderState`, main.ts:138-159).

### Component tree
- `Component.render(width): readonly string[]`, plus optional `handleInput`, `handleMouse`, `wantsKeyRelease`, `capturesViewportInput`, `invalidate` (tui.ts:124-155). Lines may be cached arrays and must not be mutated.
- `Container.render` goes through `renderChildLines`, which returns the previous `ChildLines` object unchanged when every child returned the same lines, so unchanged subtrees keep array identity (tui.ts:393-413, 470-473). A port needs this only for speed; output is the same either way.
- Focus: `setFocus` sets `focused` on `Focusable` components (tui.ts:720-789). A focused component writes `CURSOR_MARKER` (`\x1b_pi:c\x07`, an APC, tui.ts:209) at the cursor. Fake cursors are wrapped in `\x1b_pi:fc\x07`...`\x1b_pi:/fc\x07` (tui.ts:212-220) and become `\x1b[7m`...`\x1b[27m`. When the hardware cursor is shown, the fake cursor right after the marker is dropped (tui.ts:1639-1645).
- Interactive layout (im.ts:1110-1128): document (header, loaded resources, chat), pending messages, status, widgets above, editor, widgets below, footer. In fullscreen these go into `createChatViewport` (`modes/interactive/chat-viewport.ts`), which `TuiAltScreen.setLayoutRoot` renders through `layout.ts` (`renderLayoutFrame`) and `components/scroll-view.ts`.

### Render scheduling (tui.ts:1143-1211, 1285-1287)
- `requestRender()` sets `contentChanged`, then queues `scheduleRender` with `process.nextTick` once (`renderRequested` guard). `scheduleRender` starts a `setTimeout` of `max(0, 16 - (performance.now() - lastRenderAt))` (`MIN_RENDER_INTERVAL_MS = 16`, tui.ts:617). A render requested during a render schedules the next one.
- `requestRender(true)` resets renderer state (forces a full redraw) and renders on the next tick, cancelling a pending timer (tui.ts:1169-1185).
- After the focused component handles input, `requestImmediateRender()` renders on the next tick, bypassing the 16 ms throttle (tui.ts:1279-1288).
- `renderNow(force)` renders synchronously (tui.ts:1143-1150).
- `requestViewRender()` (alt-screen scrolling) leaves `contentChanged` false, so `TuiAltScreen` may reuse the previous layout's render cache (alt.ts:1710-1712).

### Frame pipeline (both renderers)
1. `render(width)`, strip leading OSC 133 `A/B/C` markers from each line (main.ts:9,269; alt.ts:74,1718). Components emit them (`components/user-message.ts:6-8`, `assistant-message.ts:15-17`), and the terminal would read 133;A as a new shell prompt.
2. `resolveFakeCursors` (tui.ts:1639-1645).
3. Alt only: search highlights, the scroll-to-end indicator, overlays, crop to the last `height` rows, selection, flashes (alt.ts:1719-1724).
4. Overlays: `compositeOverlays` (tui.ts:1508-1581). Visible overlays are sorted by `focusOrder`; each is rendered at `resolveOverlayLayout` width (default `min(80, availWidth)`, anchors, `%` sizes, margins, offsets, then clamped, tui.ts:1373-1505). The base is padded to at least the terminal height, and `compositeTuiLine` splices the overlay in with `SEGMENT_RESET` before and after it (tui.ts:482-511). Image placements under an overlay are stripped (tui.ts:520-538).
5. `extractCursorPosition` finds the last `CURSOR_MARKER` in the bottom `height` lines; the column is `visibleWidth` of the text before it (tui.ts:1613-1632).
6. `applyLineResets`: every non-image line gets `normalizeTerminalOutput(line minus markers) + "\x1b[0m\x1b]8;;\x07"` (tui.ts:479,1583-1593). Observed: every drawn row ends in `\x1b[0m\x1b]8;;\x07`.

### Main-screen differential renderer (`TuiMainScreen.doRender`, main.ts:250-626)
State: `previousLines`, `previousWidth/Height`, `cursorRow` (last content row), `hardwareCursorRow` (real cursor row, in content coordinates), `maxLinesRendered`, `previousViewportTop`, the previous Kitty image ids.
- **Full render** `fullRender(clear)` (main.ts:282-324): `\x1b[?2026h`, with `clear` also deletes the previous Kitty images and writes `\x1b[2J\x1b[H\x1b[3J` (clears scrollback too), then the lines joined by `\r\n` (multi-row Kitty images reserve their rows first, then `CSI n A`, the image, `CSI n B`), then `\x1b[?2026l`. The cursor is then on the last line.
- Decision order:
  1. First render (`previousLines` empty and size unchanged): `fullRender(false)`, no clear (main.ts:336-340). It assumes a clean screen below the cursor.
  2. Width changed: `fullRender(true)` (main.ts:343-347).
  3. Height changed: `fullRender(true)`, except on Termux (`TERMUX_VERSION`), where the software keyboard changes the height (main.ts:352-356).
  4. `clearOnShrink` (setting, off by default) and fewer lines than `maxLinesRendered` and no overlays: `fullRender(true)` (main.ts:361-365).
  5. Diff: `firstChanged`/`lastChanged` by plain string comparison over `max(old, new)` lines (missing = `""`); appended lines extend `lastChanged` to the new end; the range grows to cover any Kitty image block it touches (main.ts:368-394).
  6. Nothing changed: only reposition the hardware cursor (main.ts:397-402).
  7. Only deleted lines changed: move to the new last line, `\r`, then `\r\x1b[2K` per extra line with `\x1b[1B` between, then move back up; full render when the target is above the viewport or more lines than the height were deleted (main.ts:405-452).
  8. `firstChanged < previousViewportTop` (change scrolled out of reach): `fullRender(true)` (main.ts:456-460).
  9. Partial: `\x1b[?2026h`, delete changed Kitty images, scroll with `\r\n` when the target is below the viewport, move with `CSI n A`/`CSI n B`, then `\r` (or `\r\n` when appending right after the old last line), then for each changed line `\x1b[2K` + line, joined by `\r\n`; only `firstChanged..lastChanged` is written, not to the end. Extra old lines are cleared with `\r\n\x1b[2K` and the cursor moved back (`CSI n A`). Then `\x1b[?2026l` (main.ts:464-608).
- A line wider than the terminal throws after `stop()` and writes `pi-tui-crash.log` to the agent dir or the OS temp dir (main.ts:521-554). The alt renderer slices instead (alt.ts:1727-1730).
- `positionHardwareCursor` (main.ts:633-664) runs after every frame, outside the synchronized block: `CSI n A`/`CSI n B` to the marker row, `CSI col G`, then `\x1b[?25h` only when `showHardwareCursor`, else `\x1b[?25l`. No marker: just `\x1b[?25l`. Observed: `\x1b[3A\x1b[1G` and `\x1b[3G\x1b[?25l` after frames.
- Stop (non-preserve): write `" "`, move to the row after the content, `\r\n` (main.ts:171-179). Observed at exit: `' \x1b[4B\r\r\n'`.

### Alt-screen renderer (`TuiAltScreen.doRender`, alt.ts:1705-1814)
- Start writes `\x1b[?1049h\x1b[?7l` + mouse modes + `\x1b[2J\x1b[H\x1b[?25l` (alt.ts:394). Autowrap is off for the whole session.
- Every frame is one write: `\x1b[?2026h`, a full redraw (`previousScreen` empty or size changed) adds `\x1b[2J` (or, with Kitty uploads cached, deletes placements only), then for each row that differs from `previousScreen` (all rows on a full redraw): `\x1b[<row>;1H\x1b[2K<line>`. Then the cursor: `\x1b[<r>;<c>H` + `\x1b[?25h`/`\x1b[?25l`, or just `\x1b[?25l`. Then `\x1b[?2026l`.
- **A frame with no changed rows is still written** (observed: `\x1b[?2026h\x1b[27;1H\x1b[?25l\x1b[?2026l`), so the number of renders shows in the byte stream.
- Images: Kitty placements are drawn after all text writes when any image is on screen (alt.ts:1771-1798); uploads are cached, at most 16 offscreen images / 32 MiB transmitted / 64 MiB decoded (alt.ts:78-80, 455-503). iTerm2 images are turned off in fullscreen (alt.ts:367-371).
- Stop: `\x1b[?2026h` + delete Kitty images + mouse off + `\x1b[?7h` + `\x1b[?2026l` (alt.ts:398-411), then either `\x1b[?2026h\x1b[?1049l\x1b[?25h\x1b[?2026l` (preserve) or leave the alt screen and print the whole document into the main screen with `\r\x1b[2K` rows joined by `\r\n` (alt.ts:413-438). Interactive exit uses the setting `fullscreenExitOutput`: `transcript` switches to the regular renderer and renders the transcript there (im.ts:1026-1033). Observed at exit: the full transcript re-rendered on the main screen after `\x1b[?1049l`.

### Resize
- Unix: `process.stdout.on("resize")` calls `requestRender()` (term.ts:223, tui.ts:1058-1061). Node emits `resize` from libuv's SIGWINCH handling. `start()` also sends SIGWINCH to its own pid, since one sent while stopped is lost (term.ts:54-61,227); EACCES is ignored.
- Size: `stdout.columns || COLUMNS || 80`, `stdout.rows || LINES || 24` (term.ts:561-567), read again each frame (main.ts:252-253, alt.ts:1707-1708).
- Main screen: a width change clears the scrollback (`\x1b[3J`) and redraws everything. Alt screen: any size change gives `\x1b[2J` plus all rows.

### `terminal.ts` (`ProcessTerminal`)
- `start` (term.ts:207-238): remember `isRaw`, `setRawMode(true)`, `setEncoding("utf8")`, `resume()`, write `\x1b[?2004h` (bracketed paste), add the resize handler, self-SIGWINCH, Windows VT input (below), then the keyboard protocol query.
- Keyboard negotiation (term.ts:302-344): writes `\x1b[>7u\x1b[?u` (push flags 7 = disambiguate, event types, alternate keys, **then** query), the OSC 7501 query `\x1b]7501;?\x1b\\` unless `PI_PROGRAM_STATUS` is `1` or `0`, and DA1 `\x1b[c` as the sentinel, all in one write. Replies:
  - `CSI ? <flags> u` with flags != 0: Kitty active (`setKittyProtocolActive(true)` in keys.ts), modifyOtherKeys off.
  - flags 0: modifyOtherKeys `\x1b[>4;2m`.
  - DA1 before any Kitty reply: modifyOtherKeys `\x1b[>4;2m`.
  - OSC 7501 reply (`isProgramStatusReply`) before DA1: OSC 7501 supported; the latest status is sent again.
  - No reply at all: neither protocol is enabled and no timer fires. Only a split reply prefix (`\x1b[`, `\x1b[?123`) waits 150 ms and is then forwarded as input (term.ts:20,390-396).
  - DA1 replies are counted (`pendingKeyboardProtocolDeviceAttributes`); DA1 replies beyond that count are forwarded to the TUI, where the colour query consumes them (term.ts:316-326, tui.ts:1291-1300).
- `drainInput` (term.ts:443-479): pops the Kitty flags (`\x1b[<u`), turns modifyOtherKeys off, then swallows input until 50 ms idle or 1 s.
- `stop` (term.ts:481-533): clear progress (`\x1b]9;4;0\x07`) if active, clear program status if reported, `\x1b[?2004l`, `\x1b[<u` whenever flags were pushed (that is, always after start), `\x1b[>4;0m` if modifyOtherKeys was on, `pause()`, restore raw mode.
- `restoreOnExit` (term.ts:535-548) runs from `process.on("exit")` only when `stop()` did not (tui.ts:677-684, 1051-1054). It writes the same resets with `fs.writeSync`, because a TTY `stdout.write` may be asynchronous on Windows.
- Most mode sequences go straight to `process.stdout.write`, not through `write()`, so `PI_TUI_WRITE_LOG` (term.ts:184-197,550-559) logs only frames and TuiBase writes.
- Shift+Enter: on Apple Terminal (`TERM_PROGRAM=Apple_Terminal` on darwin) and on win32, `\r` or `\x1b\r` with the native Shift key down (native helper) becomes `\x1b[13;2u` (term.ts:63-81,404-414).

### `stdin-buffer.ts`
- Splits stdin chunks into single sequences (stdin-buffer.ts:201-280): CSI up to a final byte 0x40-0x7E, with special handling for SGR mouse; old X10 mouse `ESC [ M` + 3 bytes; OSC to BEL or ST; DCS and APC to ST; SS3 `ESC O x`; `ESC x` meta; `ESC ESC` before `[ ] O P _` emits a lone ESC (WezTerm Kitty Escape).
- **Text outside escapes is emitted one UTF-16 code unit at a time** (stdin-buffer.ts:272-276). Observed: `a😀é` arrives as `"a"`, `"\ud83d"`, `"\ude00"`, `"é"`.
- Incomplete input: a lone ESC is flushed after `escapeTimeout` (10 ms, 100 ms when `SSH_CONNECTION`/`SSH_TTY`, or `PI_TUI_ESC_TIMEOUT`; term.ts:142-159), other incomplete sequences after 50 ms (stdin-buffer.ts:23,426-440). A flushed OSC/DCS/APC prefix becomes Alt+char plus a re-parsed tail. Input starting with a known reply header (`OSC 10/11/4/7501;?`, `DCS >|`, `APC G`) waits for its terminator with no timeout (stdin-buffer.ts:28,420-425); CAN/SUB cancel it, and a new ESC aborts it.
- Bracketed paste: everything between `\x1b[200~` and `\x1b[201~` is one `paste` event (end marker found across chunks), which `ProcessTerminal` re-wraps and passes on as one input (stdin-buffer.ts:350-405, term.ts:274-278).
- Kitty: after an unmodified printable CSI-u key, an immediately following raw byte with the same codepoint is dropped (stdin-buffer.ts:193-199,444-452).

### Input routing (`TuiBase.handleTerminalInput`, tui.ts:1213-1289)
Colour replies and DA1 for a pending colour query; `CSI ? 997 ; 1|2 n` colour-scheme reports; input listeners (the alt screen's viewport keys and mouse are one, alt.ts:288, 703-817); cell-size reply `CSI 6 ; h ; w t`; `shift+ctrl+d` debug; overlay focus repair; then the focused component, dropping Kitty key releases unless `wantsKeyRelease`, followed by an immediate render.

### keys, keybindings, utils, images (ported parts)
- `rust/keys-rs` ports all 8 exports of `keys.ts` (43812/43812 cases, `rust/PORT_MAP.md:29`). `setKittyProtocolActive` is module state that `matchesKey`/`parseKey` read; in the TUI only `ProcessTerminal` sets it.
- `rust/keybindings-rs`: `KeybindingsManager` (`PORT_MAP.md:28`); `setKeybindings`, `getKeybindings`, `getSelectPageIndex` are not ported.
- `rust/utils-rs`: `visibleWidth`, `wrapTextWithAnsi`, `truncateToWidth`, `sliceByColumn`, `sliceWithWidth`, `extractSegments`, `normalizeTerminalOutput` and 9 more (`PORT_MAP.md:36`). Not ported: `getGraphemeSegmenter`, `getWordSegmenter` (Intl.Segmenter objects, utils.ts:4-19), `applyBackgroundToLine`. Widths use `get-east-asian-width` 1.6.0 (`packages/tui/package.json:55`) plus an emoji heuristic (utils.ts:22-45,248-300).
- `rust/terminal-image-rs`: the encoders, dimension parsers and `isImageLine`. Not ported: capability detection and its cache, cell dimensions, image ids, Kitty metadata and placement (`PORT_MAP.md:35`).
- Also ported: `terminal-colors` (OSC colour and scheme report parsers), `program-status`, `program-resume`, `wheel-scroll`, `colors`, `oklab`, `fuzzy`, `latex`.

### Components (`packages/tui/src/components`)
- `editor.ts` (2501 lines): word wrap with grapheme segments (`wordWrapLine`, editor.ts:124), paste markers `[paste #N +L lines]` / `[paste #N C chars]` for large pastes (editor.ts:31-39,1284-1288), autocomplete with a debounce timer (editor.ts:337,2286-2291). `autocomplete.ts` spawns `fd` for file completion (autocomplete.ts:191).
- `markdown.ts` (1170 lines) tokenizes with `marked` 18.0.11 plus `marked-cjk-friendly` (markdown.ts:1-2,240; `package.json:56-57`). Code blocks go through the theme's `highlightCode`, which is `highlight.js` 10.7.3 in the coding agent (`theme/theme.ts:29,936`; `coding-agent/package.json:54`). Links become OSC 8 only when `getCapabilities().hyperlinks` (markdown.ts:845-848).
- `select-list.ts`: `maxVisible` window centred on the selection, `(i/n)` scroll info (select-list.ts:87-104,183).
- `loader.ts`: 10 braille frames `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`, `setInterval` 80 ms, each tick calls `requestRender()` (loader.ts:11-12,77-86,93-100). The working indicator is `StatusIndicator`/`WorkingStatusIndicator` (`components/status-indicator.ts:9-49`); only an extension can change its frames (`setWorkingIndicator`, `core/extensions/types.ts:141,202`). Retry shows a seconds countdown (`components/countdown-timer.ts`).
- Layout for fullscreen: `layout.ts`, `layout-node.ts`, `components/scroll-view.ts`, `stack.ts`, `v-stack.ts`, `h-stack.ts`, `alt-screen-search.ts`.

## 2. Every sequence pi writes and every query it parses

Writes (excluding SGR inside lines):

| Sequence | Where | When |
|---|---|---|
| `\x1b[?2004h` / `\x1b[?2004l` | term.ts:220,493,538 | start / stop, exit restore |
| `\x1b[>7u\x1b[?u` | term.ts:21,312 | start: push Kitty flags 7, then query |
| `\x1b]7501;?\x1b\\` | program-status.ts:22, term.ts:311 | start, unless `PI_PROGRAM_STATUS` is `1`/`0` |
| `\x1b[c` (DA1) | term.ts:22,312; tui.ts:181-184 | sentinel after the keyboard query and after the colour query |
| `\x1b[>4;2m` / `\x1b[>4;0m` | term.ts:418,424 | modifyOtherKeys on (no Kitty) / off |
| `\x1b[<u` | term.ts:449,500,539 | pop Kitty flags at drain, stop, exit |
| `\x1b]7501;state=..[:app=..][:kind=..][:msg=<b64>]\x1b\\` | program-status.ts:47-54 | only after the terminal answered the 7501 query (or `PI_PROGRAM_STATUS=1`) |
| `\x1b]7577;...:mac=<sha256>\x1b\\` | program-resume.ts:50-67 | only with `OSC7577_TOKEN` in the env; holds pid and Unix time |
| `\x1b]9;4;3\x07` every 1 s / `\x1b]9;4;0\x07` | term.ts:15-17,617-631 | progress while streaming, when setting `showTerminalProgress` (default false, `settings-defaults.ts:37`) |
| `\x1b]0;<title>\x07` | term.ts:600-604, im.ts:1279-1281 | `π - <cwd basename>` or with session name; control chars replaced |
| `\x1b[?25l` / `\x1b[?25h` | term.ts:580-586, main.ts:659-663, alt.ts:1803-1805 | each frame, start, stop |
| `\x1b[?2031h` / `\x1b[?2031l` | tui.ts:665,1064-1066,1089-1097,1130-1132 | colour-scheme change notifications while the theme follows the terminal |
| `\x1b]10;?\x07\x1b]11;?\x07` + `\x1b]4;0..15;?\x07` + `\x1b[c` | tui.ts:181-184,1655-1677 | `queryTerminalColors`, from the theme controller at start and after each scheme report |
| `\x1b[16t` | tui.ts:1116-1124 | start, only when images are supported |
| `\x1b[?2026h` / `\x1b[?2026l` | main.ts:285,307,465,577; alt.ts:72-73 | around every frame; support is never queried (no DECRQM) |
| `\x1b[2J\x1b[H\x1b[3J` | main.ts:288 | main-screen full redraw after the first |
| `\x1b[2K`, `\r`, `\r\n`, `CSI n A/B`, `CSI n G` | main.ts | main-screen moves and clears |
| `\x1b[?1049h\x1b[?7l` ... `\x1b[2J\x1b[H\x1b[?25l` | alt.ts:63-66,394 | fullscreen start |
| `\x1b[?1000h\x1b[?1002h[\x1b[?1003h]\x1b[?1004h\x1b[?1006h` | alt.ts:67-69,381-393 | fullscreen with mouse on; `?1003` (all motion) left out under `TMUX`, `ZELLIJ`, `STY`, `TERM=tmux*|screen*` |
| `\x1b[?1006l\x1b[?1004l\x1b[?1003l\x1b[?1002l\x1b[?1000l`, `\x1b[?7h`, `\x1b[?1049l` | alt.ts:398-448 | fullscreen stop / exit |
| `\x1b[<r>;<c>H` | alt.ts:1782-1802 | every alt row write and the cursor |
| `\x1b]52;c;<base64>\x07` | alt.ts:1509 | copy selection when no `copySelection` callback (interactive passes one, `tui-renderer.ts:39-46`) |
| `\x1b]8;;\x07` | tui.ts:479 | after every line; `\x1b]8;;<url>\x07` hyperlinks via `hyperlink()` (terminal-image.ts:812) |
| `\x1b_G...` (Kitty), `\x1b]1337;File=...` (iTerm2) | terminal-image.ts:291-416 | images, by capability |

Parsed replies and unsolicited input:
- `CSI ? <n> u` (Kitty flags), `CSI ? <params> c` (DA1): term.ts:28-39.
- `OSC 10/11/4;<n>;<color>` (BEL or ST): terminal-colors.ts:41,48. Completes when DA1 arrives or all 18 replied; timeout 100 ms from the theme controller (`theme/theme-controller.ts:25,34`), after which the result has what arrived so far and late replies go to `onLateReply` and re-theme (theme-controller.ts:189-216). The palette counts only when all 16 arrived (tui.ts:1325-1328).
- `CSI ? 997 ; 1|2 n` (dark/light): terminal-colors.ts:42,85; makes the theme query colours again (theme-controller.ts:241-247).
- `CSI 6 ; h ; w t` (cell size): tui.ts:1349-1367; zero values are ignored. Default cell 9x18 px (terminal-image.ts:39).
- `OSC 7501;?...`: program-status.ts:25-27.
- `CSI I` / `CSI O` focus (alt.ts:70-71), SGR mouse `CSI < b;x;y M|m` and X10 mouse (alt.ts:987-1041), bracketed paste.
- Not sent by pi: DECRQM (`CSI ? 2026 $ p`), XTVERSION (`CSI > q`), `CSI ? 996 n`, DSR `CSI 6 n`, `CSI 14/18 t`. stdin-buffer still recognizes XTVERSION and Kitty graphics replies (stdin-buffer.ts:27-28) for extensions.

Observed startup, fullscreen, no replies: `\x1b[?1049h\x1b[?7l\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1004h\x1b[?1006h\x1b[2J\x1b[H\x1b[?25l`, `\x1b[?2004h`, `\x1b[>7u\x1b[?u\x1b]7501;?\x1b\\\x1b[c`, `\x1b[?25l`, `\x1b[?2031h`, the colour query, an empty frame at once, then after the 100 ms timeout the title and the header frame in grey (`\x1b[39m\x1b[2m`). When the harness answered (`\x1b[?7u\x1b[?62;22c`, then the colours and DA1), the first full frame came about 10 ms later with palette colours (`\x1b[38;5;137m`), and no modifyOtherKeys was sent. Regular mode starts the same without the alt-screen line; its first frame is not cleared and begins with an empty line.

## 3. Timing and nondeterminism

- Throttle: 16 ms between frames for `requestRender`, next tick for input (tui.ts:617,1169-1211). How many frames a burst of changes makes depends on wall-clock time, and every frame is written, even an empty alt one.
- Spinner: 80 ms interval while working (loader.ts:12); the retry countdown ticks each second.
- Colour query: 100 ms timeout (theme-controller.ts:25). The startup header is built after `waitForTerminalColors()` (im.ts:1145-1148), so with a silent terminal its colours depend on the timeout, and a late reply changes the theme again.
- Keyboard protocol: no timeout. With no reply the session stays on legacy keys, and the bytes for Shift+Enter, Ctrl+letters and similar keys depend on the terminal profile.
- Double Ctrl+C within 500 ms quits (im.ts:4534-4540); double Esc within 500 ms on an empty editor opens tree/fork (im.ts:3292-3305). Alt-screen double click 500 ms (alt.ts:81), selection auto-scroll 50 ms (alt.ts:1315), wheel acceleration uses `performance.now()` (alt.ts:730).
- Escape timeouts 10/50/150 ms (above). A harness that writes `ESC` and `[A` in separate writes less than 10 ms apart gets Up; more than 10 ms apart gets Escape, then `[`, `A`.
- Async ordering: `process.nextTick` render requests, `setTimeout` throttle, stdin `data` events, HTTP stream chunks from the fake provider, and `await`s in startup (extensions, session, resources) interleave. The frames between checkpoints are not deterministic; the screen at a quiet point is.
- Random and clock values: Kitty image ids are `Math.random` (terminal-image.ts:285-289); OSC 7577 carries pid and time; debug logs carry dates (main.ts:330,525,582); session and tree selectors show relative times (`components/session-selector.ts:26`, `tree-selector.ts:867`); `toLocaleString` in stats (im.ts:7010-7041).
- Capability detection is read once from the env and cached (terminal-image.ts:71-155,161-191): `TERM_PROGRAM`, `TERMINAL_EMULATOR`, `TERM`, `COLORTERM` (`truecolor`/`24bit` or `*-direct` give truecolor), `TMUX` (then `tmux display-message -p '#{client_termfeatures}'` with a 250 ms timeout decides hyperlinks, terminal-image.ts:55-69), `KITTY_WINDOW_ID`, `GHOSTTY_RESOURCES_DIR`, `WEZTERM_PANE`, `WARP_*`, `ITERM_SESSION_ID`, `WT_SESSION`, `ALACRITTY_WINDOW_ID`, `ORCA_IMAGE_PROTOCOL`, and the overrides `PI_HYPERLINKS`, `PI_IMAGE_PROTOCOL`, `PI_TRUE_COLOR`. Unknown terminals get 256 colours, no images and no hyperlinks (observed: `38;5;n`).
- chalk: `theme.bold/italic/underline/inverse/strikethrough` go through chalk (theme.ts:315-331), whose level comes from supports-color (`TERM`, `COLORTERM`, `FORCE_COLOR`, `NO_COLOR`, CI variables, `isTTY`). `rust/pi-env.sh` sets `TERM=dumb`, which turns chalk off; TUI cases must set `TERM` themselves.
- Other env that changes the screen or bytes: `SSH_CONNECTION`/`SSH_TTY`, `TERMUX_VERSION`, `COLORFGBG` (theme.ts:615), `OSC7577_TOKEN`, `PI_PROGRAM_STATUS`, `PI_TUI_ESC_TIMEOUT`, `PI_TUI_WRITE_LOG`, `PI_TUI_DEBUG`, `PI_TUI_DEBUG_REDRAW`, `COLUMNS`/`LINES`, `LANG`, `HOME` (header shows `~`), cwd basename (title), `PATH` (observed startup warnings `fd not found` / `ripgrep not found` appear only when those tools are missing), the pi version in the header.
- Size: the pty size, read every frame. A resize is a SIGWINCH followed by an async render.

## 4. Platform differences

macOS and Linux:
- Node's `setRawMode(true)` uses libuv's raw mode, which keeps `OPOST|ONLCR`, unlike `cfmakeraw`. Observed: pi's `\r\n` arrives from the pty as `\r\r\n`. A Rust port that uses `cfmakeraw` (crossterm) sends `\r\n` instead: the screen is the same, the bytes are not. `ISIG` is off, so Ctrl+C arrives as `\x03` and Ctrl+Z as `\x1a`; `ICRNL` is off, so Enter arrives as `\r`.
- libuv reopens a tty stdin so that non-blocking mode does not leak into the shell that shares the file. A Rust port must not set `O_NONBLOCK` on fd 0; read it from a blocking thread instead.
- Stdin is decoded with a UTF-8 `StringDecoder` (`setEncoding("utf8")`, term.ts:216): a split multi-byte character waits for the next chunk; invalid bytes become U+FFFD.
- TTY `stdout.write` is synchronous on POSIX, so one `write()` call is one `write(2)`. A pty reader may still join or split chunks.
- Suspend: Ctrl+Z (`app.suspend`) or an external SIGTSTP stops the TUI, sends SIGTSTP to the process group, and restarts on SIGCONT with `requestRender(true)` (im.ts:4714-4748, tui.ts:1099-1114). SIGTERM/SIGHUP shut down gracefully (im.ts:4662-4706).
- Native helper on darwin: `isModifierPressed` for the Apple Terminal Shift+Enter fix (`native-platform.ts`, `native/darwin`).

Windows:
- No SIGWINCH: `refreshTerminalDimensions` is a no-op (term.ts:55). libuv watches the console for size changes and emits `resize`.
- `setRawMode(true)` clears line, echo and processed input. libuv reads `ReadConsoleInputW` records and turns key events into VT-like sequences itself, which loses modifiers (Shift+Tab arrives as `\t`). pi's native helper adds `ENABLE_VIRTUAL_TERMINAL_INPUT` after raw mode (term.ts:229-233,434-441; `native/win32/src/win32-platform.c:39-40`), so the console sends real VT sequences. Without the helper (arch other than x64/arm64, or a missing prebuild) Shift+Tab is Tab.
- Shift+Enter: `\r` with `GetAsyncKeyState(VK_SHIFT)` down becomes `\x1b[13;2u` (term.ts:406-407; win32-platform.c:22).
- TTY writes are asynchronous; the exit restore uses `fs.writeSync` (term.ts:543-544).
- No suspend: Ctrl+Z shows "Suspend to background is not supported on Windows" (im.ts:4715-4718). Right-click paste exists only on Windows, except in vscode and tabby (alt.ts:204-210).
- Capabilities: `WT_SESSION` gives truecolor plus hyperlinks; any other win32 console gets truecolor without hyperlinks (terminal-image.ts:128-130,150-152).
- ConPTY (Windows Terminal, VS Code and any pty on Windows) parses pi's output and writes its own re-rendering of the screen, so the bytes the outer terminal receives are not the bytes pi wrote. Unknown, to verify on Windows: which of DA1, Kitty `CSI ? u`, OSC 10/11/4, OSC 7501 and `?2026` ConPTY answers itself, passes on or drops, and how libuv maps Alt and surrogate pairs in VT input mode.

## 5. Rust crates for the primitives

Use crates that write nothing to the terminal:
- Unix termios: `rustix::termios` (`tcgetattr`/`tcsetattr`, `tcgetwinsize`), setting libuv's raw flags rather than `cfmakeraw`: clear `BRKINT ICRNL INPCK ISTRIP IXON` in iflag, set `ONLCR` (keep `OPOST`), set `CS8`, clear `ECHO ICANON IEXTEN ISIG`, `VMIN=1 VTIME=0`. Check these flags against `stty -a` on a pty under Node before relying on them. `rustix` 0.38/1.1 and `libc` are already in `~/.cargo/registry`.
- Signals: `signal-hook` (0.3.18 in the registry) for SIGWINCH, SIGTSTP, SIGCONT, SIGTERM, SIGHUP, SIGINT. Suspend needs a real stop: restore, then `raise(SIGSTOP)` or the default SIGTSTP.
- Stdin: a blocking reader thread on fd 0 feeding a channel into the tokio runtime (ADR-012), or `tokio::io::unix::AsyncFd` on a reopened `/dev/tty`. Decode UTF-8 the way `StringDecoder` does.
- Windows: `windows-sys` (0.59/0.61 in the registry), features `Win32_System_Console` (`GetConsoleMode`, `SetConsoleMode`, `ReadConsoleInputW`, `GetConsoleScreenBufferInfo`, `WINDOW_BUFFER_SIZE_EVENT`) and `Win32_UI_Input_KeyboardAndMouse` (`GetAsyncKeyState`). Write with `WriteConsoleW` or Rust's std stdout, which converts UTF-8 to UTF-16 for consoles.
- `crossterm` (0.29.0 in the registry): `terminal::size()` is usable. `enable_raw_mode` uses `cfmakeraw` (`crossterm-0.29.0/src/terminal/sys/unix.rs:302`), which turns `OPOST` off; its event reader parses and drops input that pi needs raw; `supports_keyboard_enhancement` writes its own `CSI ? u` + DA1; its commands (`EnterAlternateScreen`, `EnableMouseCapture` with `?1015h`, `Clear`, `SetTitle`, cursor moves) write their own sequences. Do not use it for raw mode, input or drawing.
- Write their own sequences, so not for drawing: crossterm, termion, termwiz, console, ratatui. No escapes: rustix, libc, nix, signal-hook, mio, windows-sys.

## 6. Snapshot harness design

`rust-anything app record` runs commands with pipes, not a pty. The one case of a TUI command, `example-037-resume`, runs without a tty, and its stdout is only the exit restore `\x1b[?25h\x1b[?2004l\x1b[<u`.

### Installed (2026-11-27)
- Python 3.15.2 with the stdlib `pty`, `termios`, `fcntl`, `select` (works: the experiment above). Not installed: `pyte`, `pexpect`, `ptyprocess`.
- `node-pty`: not in `node_modules`. `@xterm/headless` 5.5.0 is (a devDependency of `packages/tui`, `package.json:60`), and pi-tui's own tests use it as the screen model (`packages/tui/test/virtual-terminal.ts`).
- `/usr/bin/script` (BSD), `/usr/bin/expect`, `/opt/homebrew/bin/tmux`. No asciinema.
- Rust registry: `crossterm`, `rustix`, `nix`, `signal-hook`, `mio`, `windows-sys`, `libc`. No `vt100`, `alacritty_terminal`, `vte`, `portable-pty`, `expectrl`.

### What to compare
Recommendation: ADR-003's "byte for byte" for the TUI should mean **the normalized screen state at each checkpoint is identical**, not the raw stream:
- (b) Screen state, the gate: every cell's grapheme and attributes (fg, bg, bold, dim, italic, underline, inverse, strikethrough, OSC 8 link), cursor position and visibility, which screen is active, terminal modes (bracketed paste, mouse modes, autowrap, focus events, `?2031`, the Kitty flag stack, modifyOtherKeys), the window title and, for regular mode, the scrollback. After exit, the main screen plus scrollback.
- (a) Raw bytes: an ordered list of the control sequences outside frames (queries, mode set/reset, title, OSC 9/7501/52/7577) must match exactly. Full frames must match only in cases marked deterministic (no spinner on screen, a single-chunk reply, keys sent one at a time after quiet). Otherwise the stream diff is reported but does not fail the case, because the frame count depends on timing. On Windows, ConPTY rewrites the bytes, so only (b) applies there.
- The differential renderer's bytes are deterministic given its input (the frames and the size), so unit cases should check them exactly: record `TuiMainScreen`/`TuiAltScreen` with a terminal that captures `write()` calls (like `VirtualTerminal`), feeding fixed line arrays and sizes and calling `renderNow()`. This shifts byte equality from the app, where timing breaks it, to the unit, where it holds.

### Normalization
Version in the header (`v1.7.0`), the agent dir and temp paths, Kitty image ids (`i=<n>`), dates and relative times, `\r\r\n` vs `\r\n` (pty ONLCR) in the raw stream, and chunk boundaries (compare the joined stream). The fake provider's reply hash (`fake reply <hash>`) is deterministic, so leave it.

### Driver
- Run through `rust/pi-env.sh` (isolated `HOME`, agent dir, fake provider on 127.0.0.1:47811, lock), overriding `TERM=xterm-256color`, `LANG=C.UTF-8`, a fixed `PATH` (node plus a fixed tool dir, so the fd/rg warnings are the same everywhere), a fixed cwd name, and none of the terminal-identity variables in section 3. Command: `node packages/coding-agent/dist/cli.js --model fake/fake-1 [--tui-mode regular|fullscreen] ...`, then the Rust `pi` for replay.
- Open a pty of a fixed size (default 100x30; cases may set others), start the child on it, read the master in a loop, feed every chunk to the screen model and to a byte log with timestamps.
- Act as the terminal. Scan the output, with a rolling buffer across reads, for the known queries and answer each in order, from a fixed profile in the case:
  - `kitty` (default): `CSI ? u` -> `\x1b[?7u`; colours -> `\x1b]10;rgb:..\x07`, `\x1b]11;rgb:..\x07`, 16 x `\x1b]4;n;rgb:..\x07`; each `\x1b[c` -> `\x1b[?62;22c`; `\x1b[16t` -> `\x1b[6;18;9t`.
  - `legacy`: no Kitty reply, DA1 only (pi then sends `\x1b[>4;2m`), colours answered.
  - `silent`: no answers. Valid for final screens, but timing-dependent in between (100 ms colour timeout).
  - Never answer OSC 7501 (or set `PI_PROGRAM_STATUS=0`), never send `?997` reports, focus or mouse events unless a step asks.
- Steps: `send <keys>` (named keys mapped to fixed bytes per profile, written as one write per key), `paste <text>` (wrapped in `\x1b[200~`/`\x1b[201~`), `wait <predicate>` (a regex on the screen text, a cursor position, or "row N equals"), `quiet <ms>` (no output for that long after the predicate held), `resize <cols>x<rows>` (`TIOCSWINSZ` on the master, which sends SIGWINCH), `snapshot <name>`, `signal TERM`, `expect-exit <code>`.
- Deterministic waits: wait on the screen, never sleep. Each `wait` has a timeout (e.g. 10 s) that fails the case. After the predicate holds, also wait until output has been quiet for 200 ms, longer than the 100 ms colour timeout and the 150 ms fragment timeout but shorter than the 500 ms double-key windows. Snapshot only screens without a running spinner (for example after the footer shows the token counts and the editor is empty). For double Ctrl+C/Esc, send the second key 100 ms after the first; for single ones, wait 600 ms before the next of the same key. Send `ESC` alone, then wait 50 ms before the next key.
- Screen model: one emulator, pinned, used for both record and replay; its quirks then cancel out. Today's no-install choice is `@xterm/headless` 5.5.0 (what pi-tui's tests trust), fed from the Python stdlib pty driver through a small Node helper. The target is a Rust harness crate (dev only) using `portable-pty` (which supports ConPTY on Windows, ADR-006) and `vt100`, which gives cells with attributes, cursor, alt-screen and mode flags. Adding these to a test-only crate does not affect the shipped binary.
- Storage, next to `app-cases/` in a new `tui-cases/`: `<name>.toml` (args, env, size, profile, steps), `<name>.in/` (agent dir fixture, as app cases use), `<name>.screens` (per snapshot: text grid, attribute runs, cursor, modes, title), `<name>.controls` (ordered non-frame sequences), `<name>.bytes` (normalized raw stream, advisory unless `deterministic = true`), and the fake provider's request dump hashes. Replay runs the same steps against `--build rust/app/target/debug/pi` and diffs the screens and controls; differences go to `known-diffs.jsonl` with the user's approval, as for app cases.

## 7. Port order inside `packages/tui`, and risks

Order (smallest dependable pieces first; each recorded as a unit before the next):
1. Small pure units not yet ported: `kill-ring.ts`, `undo-stack.ts`, `word-navigation.ts`, `utils.ts` rest (`applyBackgroundToLine`, Intl.Segmenter replacements), `keybindings.ts` rest.
2. `stdin-buffer.ts` with an injected clock (inputs: chunk lists with gaps; outputs: emitted `data`/`paste` events).
3. `terminal-image.ts` stateful parts: `detectCapabilities` as a pure function of an env map (with the tmux probe injected), image ids injected, Kitty metadata and placement.
4. Leaf components, each a pure `render(width)`: `text`, `truncated-text`, `spacer`, `box`, `v-stack`/`h-stack`/`stack`, `select-list`, `settings-list`, `input`, `image`, `loader`/`cancellable-loader` (tick driven by the test), `mouse-region`, `alt-screen-flash`.
5. `markdown.ts`, which needs `marked` 18.0.11 and `marked-cjk-friendly` tokenization ported or matched, and `highlight.js` 10.7.3 output for code blocks (coding agent).
6. `editor.ts` and `autocomplete.ts` (the `fd` spawn behind an injected function).
7. `tui.ts` pure parts: `Container`/`renderChildLines`, `compositeTuiLine`, `resolveOverlayLayout`, `compositeOverlays`, `resolveFakeCursors`, `extractCursorPosition`, `applyLineResets`, overlay focus rules.
8. `tui-main-screen.ts` `doRender` against a capturing terminal (byte-exact unit cases, including width/height changes, shrink, overlays, images).
9. `layout.ts`, `layout-node.ts`, `scroll-view.ts`, `alt-screen-search.ts`, then `tui-alt-screen.ts` (frames, then mouse, selection, search).
10. `TuiBase` scheduling (16 ms throttle, next-tick renders) and `terminal.ts` (`ProcessTerminal`) on rustix/signal-hook/windows-sys, checked only by the pty harness.
11. `modes/interactive`, against `tui-cases/`.

Risks and unknowns:
- `marked` and `highlight.js` are large dependencies with exact output; Markdown and code blocks are on almost every screen.
- Grapheme segmentation: Node 26's ICU `Intl.Segmenter` versus a Rust crate (`unicode-segmentation` or ICU4X); `get-east-asian-width` 1.6.0 tables; the emoji width heuristic. HANDOFF.md already notes Unicode version lag (`format-rs`).
- Lone surrogates (trap 15) need UTF-16 strings or an equivalent at the input boundary.
- The JS event loop order (nextTick, microtasks, timers, I/O) decides which state a frame shows; the Rust loop must keep the same ordering where it changes a frame.
- Windows: ConPTY's answers to queries, libuv's console input translation, the native helper's role. None of this can be recorded on macOS.
- Extensions (ADR-002) render components through the Node host; their TUI output crosses the wire.
- The theme depends on the colour replies and on chalk's level; both must be pinned in every case.

### Semantic traps
1. The default renderer is fullscreen (alt screen); regular mode is a different renderer with a different diff, and both need cases.
2. The alt renderer writes a frame even when no row changed (synchronized block, cursor move, `?25l`), so the frame count is visible in the bytes.
3. The main renderer's first frame does not clear the screen; later full redraws clear the scrollback too (`\x1b[3J`). Height changes redraw everything except on Termux.
4. Only lines `firstChanged..lastChanged` are rewritten, not everything to the end; line comparison is plain string equality after `applyLineResets`.
5. Every non-image line ends in `\x1b[0m\x1b]8;;\x07`, and every overlay splice is wrapped in the same reset.
6. `CURSOR_MARKER`, fake-cursor markers and leading OSC 133 markers are internal and must never reach the terminal. With `showHardwareCursor` off (default), the cursor is a reverse-video fake cursor and the hardware cursor is still moved (`CSI n G`) but hidden.
7. Hardware cursor placement is written after `\x1b[?2026l`, outside the synchronized block.
8. Kitty flags are pushed before the query, so `\x1b[<u` is sent at stop whether or not the terminal replied.
9. No reply to the keyboard query means no Kitty and no modifyOtherKeys, and no timeout; DA1 without a Kitty reply means modifyOtherKeys `\x1b[>4;2m`.
10. DA1 is the sentinel for two queries; `ProcessTerminal` consumes as many DA1 replies as it is owed before the TUI's colour query sees any. Reply order matters.
11. The colour query times out at 100 ms; late replies still re-theme. The startup header waits for it.
12. With an unknown terminal, colours are 256-colour SGR (`38;5;n`) unless `COLORTERM` says truecolor; hyperlinks are plain `text (url)` and images are off.
13. Bold, italic, underline, inverse and strikethrough go through chalk, whose level follows `TERM`/`FORCE_COLOR`/`NO_COLOR`/isTTY.
14. libuv raw mode keeps `ONLCR`, so pi's `\r\n` reaches a pty as `\r\r\n`; `cfmakeraw` changes the bytes.
15. Plain text input reaches components one UTF-16 code unit at a time, so an emoji is two `handleInput` calls with lone surrogates.
16. A lone ESC waits 10 ms (100 ms over SSH, `PI_TUI_ESC_TIMEOUT`), other partial sequences 50 ms, split protocol replies 150 ms; recognized reply headers wait for their terminator with no timeout.
17. A raw printable byte right after the same key as a Kitty CSI-u sequence is dropped.
18. A bracketed paste is one input; large pastes become `[paste #N ...]` markers in the editor.
19. Double Ctrl+C and double Esc are 500 ms wall-clock windows.
20. The alt screen leaves out all-motion mouse (`?1003`) under tmux, screen and zellij.
21. Capabilities are detected once from the env (and a `tmux display-message` probe with a 250 ms timeout) and cached for the process; `TuiAltScreen` turns iTerm2 images off and back on.
22. `requestRender()` frames are throttled to 16 ms; input frames are not.
23. A line wider than the terminal throws in the main renderer (after `stop()`, with a crash log) but is cut in the alt renderer.
24. Size falls back to `COLUMNS`/`LINES`, then 80x24, and is read every frame.
25. Mode sequences bypass `Terminal.write`, so `PI_TUI_WRITE_LOG` is not a full record; capture at the pty.
26. Exit paths differ: `stop()`, `process.on("exit")` restore with `fs.writeSync`, the fullscreen transcript printed to the main screen on exit, and suspend/resume with a forced full redraw.
27. Kitty image ids are random; OSC 7577 carries pid and time; neither can be compared without normalizing.
28. Startup screens depend on `PATH` (fd/rg warnings), `HOME`, the cwd basename and the pi version.
29. Windows uses ConPTY, which re-renders output; only screen snapshots can be compared there.
30. Render writes are cut into 1 MiB chunks (main.ts:12-77); chunk boundaries mean nothing, so compare the joined stream.
