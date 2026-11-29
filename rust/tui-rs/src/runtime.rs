//! The parts of Node's event loop and `process` the TUI relies on (research/tui.md section 3 and 4), on one thread.
//!
//! - Macrotasks: timers (`setTimeout`, ordered by due time, then by creation) and I/O events (stdin chunks and
//!   signals, sent by helper threads over a channel). Each runs on its own, then `process.nextTick` callbacks
//!   drain, then the ready futures (promise reactions), then ticks again, until both are empty: Node's
//!   `processTicksAndRejections`.
//! - `process.stdin`: a blocking reader thread on fd 0 (O_NONBLOCK is never set), paused and resumed like a
//!   Readable, decoded like `setEncoding("utf8")` ([`StringDecoder`]), `data` listeners in order.
//! - `process.stdout`: synchronous writes (a TTY write is one `write(2)` loop on POSIX), and `columns`/`rows`
//!   cached and refreshed on SIGWINCH, with `resize` emitted only when they changed (Node's `_refreshSize`).
//! - Signals: SIGWINCH, SIGTERM and SIGHUP from a `signal-hook` thread. With no listener, SIGTERM and SIGHUP do
//!   what Node does without one: the default action. SIGINT keeps its default: with ISIG off Ctrl+C is input, and
//!   the original only listens for SIGINT while suspended.
//!   shortcut: SIGTSTP/SIGCONT (suspend and resume) are not handled yet, add them with the suspend slice.
//! - `process.exit`: the `exit` listeners, then the original terminal mode back (libuv's `uv_tty_reset_mode`),
//!   then `std::process::exit`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

pub use signal_hook::consts::{SIGHUP, SIGTERM, SIGWINCH};

/// An event a helper thread hands to the loop.
pub enum Io {
    Stdin(Vec<u8>),
    /// End of stdin or a read error: the reader stopped.
    StdinEnd,
    Signal(i32),
    /// A message for the `message` listeners (an app's worker thread reporting back).
    Message(serde_json::Value),
}

type Task = Pin<Box<dyn Future<Output = ()>>>;

struct TaskWaker {
    id: usize,
    ready: Arc<Mutex<VecDeque<usize>>>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.ready
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(self.id);
    }
}

/// The reader thread's gate: `true` while stdin flows (`resume()`), `false` while paused.
type Gate = Arc<(Mutex<bool>, Condvar)>;
type Callback = Box<dyn FnOnce()>;
type SignalListener = (u64, i32, Rc<dyn Fn()>);
type Listeners<F> = RefCell<Vec<(u64, Rc<F>)>>;
type Uncaught = Option<Rc<dyn Fn(&str)>>;

struct Loop {
    ticks: RefCell<VecDeque<Callback>>,
    timers: RefCell<BTreeMap<(Instant, u64), Callback>>,
    timer_due: RefCell<HashMap<u64, Instant>>,
    seq: Cell<u64>,
    tasks: RefCell<HashMap<usize, Task>>,
    next_task: Cell<usize>,
    ready: Arc<Mutex<VecDeque<usize>>>,
    tx: Sender<Io>,
    rx: Receiver<Io>,
    // process.stdin
    stdin_gate: RefCell<Option<Gate>>,
    decoder: RefCell<StringDecoder>,
    stdin_listeners: Listeners<dyn Fn(&str)>,
    // process.stdout
    size: Cell<Option<(u16, u16)>>,
    resize_listeners: Listeners<dyn Fn()>,
    signals_started: Cell<bool>,
    signal_listeners: RefCell<Vec<SignalListener>>,
    exit_listeners: Listeners<dyn Fn()>,
    message_listeners: Listeners<dyn Fn(&serde_json::Value)>,
    uncaught: RefCell<Uncaught>,
    /// The terminal mode before raw mode, while raw mode is on (libuv's `orig_termios`).
    original_mode: RefCell<Option<rustix::termios::Termios>>,
}

thread_local! {
    static LOOP: Loop = Loop::new();
}

impl Loop {
    fn new() -> Loop {
        let (tx, rx) = channel();
        Loop {
            ticks: RefCell::default(),
            timers: RefCell::default(),
            timer_due: RefCell::default(),
            seq: Cell::new(0),
            tasks: RefCell::default(),
            next_task: Cell::new(0),
            ready: Arc::default(),
            tx,
            rx,
            stdin_gate: RefCell::default(),
            decoder: RefCell::default(),
            stdin_listeners: RefCell::default(),
            size: Cell::new(None),
            resize_listeners: RefCell::default(),
            signals_started: Cell::new(false),
            signal_listeners: RefCell::default(),
            exit_listeners: RefCell::default(),
            message_listeners: RefCell::default(),
            uncaught: RefCell::default(),
            original_mode: RefCell::default(),
        }
    }

    fn id(&self) -> u64 {
        let id = self.seq.get() + 1;
        self.seq.set(id);
        id
    }
}

fn with<T>(f: impl FnOnce(&Loop) -> T) -> T {
    LOOP.with(f)
}

// ---- ticks, timers, tasks ----------------------------------------------------------------------------------------

/// `process.nextTick(f)`.
pub fn next_tick(f: impl FnOnce() + 'static) {
    with(|l| l.ticks.borrow_mut().push_back(Box::new(f)));
}

/// A `setTimeout` handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer(u64);

/// `setTimeout(f, ms)`: a delay outside [1, 2^31 - 1] (or NaN) becomes 1 ms, as in Node.
pub fn set_timeout(ms: f64, f: impl FnOnce() + 'static) -> Timer {
    let ms = if (1.0..=2_147_483_647.0).contains(&ms) {
        ms
    } else {
        1.0
    };
    with(|l| {
        let id = l.id();
        let due = Instant::now() + Duration::from_secs_f64(ms / 1000.0);
        l.timers.borrow_mut().insert((due, id), Box::new(f));
        l.timer_due.borrow_mut().insert(id, due);
        Timer(id)
    })
}

/// `clearTimeout(timer)`; clearing a fired or cleared timer does nothing.
pub fn clear_timeout(timer: Timer) {
    with(|l| {
        if let Some(due) = l.timer_due.borrow_mut().remove(&timer.0) {
            l.timers.borrow_mut().remove(&(due, timer.0));
        }
    });
}

/// A `setInterval` handle.
#[derive(Clone, Default)]
pub struct Interval(Rc<Cell<Option<Timer>>>);

/// `setInterval(f, ms)`: re-armed for `ms` after each run, from when the run started (Node's `_idleStart`).
pub fn set_interval(ms: f64, f: impl Fn() + 'static) -> Interval {
    fn arm(ms: f64, f: Rc<dyn Fn()>, handle: Interval) {
        let next = handle.clone();
        let timer = set_timeout(ms, move || {
            arm(ms, f.clone(), next.clone());
            f();
        });
        handle.0.set(Some(timer));
    }
    let handle = Interval::default();
    arm(ms, Rc::new(f), handle.clone());
    handle
}

/// `clearInterval(interval)`, also from inside its own callback.
pub fn clear_interval(interval: &Interval) {
    if let Some(timer) = interval.0.take() {
        clear_timeout(timer);
    }
}

/// Starts an async function as calling it in JS does: it runs now, up to its first `await` that waits.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    let id = with(|l| {
        let id = l.next_task.get();
        l.next_task.set(id + 1);
        l.tasks.borrow_mut().insert(id, Box::pin(future));
        id
    });
    poll_task(id);
}

fn poll_task(id: usize) {
    let (task, ready) = with(|l| (l.tasks.borrow_mut().remove(&id), l.ready.clone()));
    let Some(mut task) = task else { return };
    let waker = Waker::from(Arc::new(TaskWaker { id, ready }));
    if task
        .as_mut()
        .poll(&mut Context::from_waker(&waker))
        .is_pending()
    {
        with(|l| l.tasks.borrow_mut().insert(id, task));
    }
}

/// `processTicksAndRejections`: ticks, then every ready task (newly woken ones too), until both are empty.
fn drain() {
    loop {
        while let Some(tick) = with(|l| l.ticks.borrow_mut().pop_front()) {
            tick();
        }
        let first = with(|l| {
            l.ready
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
        });
        let Some(mut id) = first else { return };
        loop {
            poll_task(id);
            match with(|l| {
                l.ready
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front()
            }) {
                Some(next) => id = next,
                None => break,
            }
        }
    }
}

/// A promise: resolved once, awaited by any number of tasks.
pub struct Deferred<T: Clone> {
    state: Rc<RefCell<(Option<T>, Vec<Waker>)>>,
}

impl<T: Clone> Clone for Deferred<T> {
    fn clone(&self) -> Self {
        Deferred {
            state: self.state.clone(),
        }
    }
}

impl<T: Clone> Default for Deferred<T> {
    fn default() -> Self {
        Deferred {
            state: Rc::new(RefCell::new((None, Vec::new()))),
        }
    }
}

impl<T: Clone> Deferred<T> {
    pub fn resolved(value: T) -> Self {
        let d = Deferred::default();
        d.resolve(value);
        d
    }

    /// `resolve(value)`; later calls do nothing, as for a promise.
    pub fn resolve(&self, value: T) {
        let wakers = {
            let mut state = self.state.borrow_mut();
            if state.0.is_some() {
                return;
            }
            state.0 = Some(value);
            std::mem::take(&mut state.1)
        };
        for w in wakers {
            w.wake();
        }
    }

    pub fn is_resolved(&self) -> bool {
        self.state.borrow().0.is_some()
    }
}

impl<T: Clone> Future for Deferred<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut state = self.state.borrow_mut();
        match &state.0 {
            Some(v) => Poll::Ready(v.clone()),
            None => {
                state.1.push(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// `await` on a value that is not a pending promise: the rest runs in a later microtask turn.
pub async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

/// `new Promise((resolve) => setTimeout(resolve, ms))`.
pub fn sleep(ms: f64) -> Deferred<()> {
    let d = Deferred::default();
    let r = d.clone();
    set_timeout(ms, move || r.resolve(()));
    d
}

// ---- the loop -----------------------------------------------------------------------------------------------------

/// A sender for helper threads.
pub fn io_sender() -> Sender<Io> {
    with(|l| l.tx.clone())
}

fn next_due_timer() -> Option<Instant> {
    with(|l| l.timers.borrow().keys().next().map(|(due, _)| *due))
}

fn take_due_timer(now: Instant) -> Option<Callback> {
    with(|l| {
        let key = *l.timers.borrow().keys().next()?;
        if key.0 > now {
            return None;
        }
        l.timer_due.borrow_mut().remove(&key.1);
        l.timers.borrow_mut().remove(&key)
    })
}

/// Runs the loop until [`exit`]. Starting work is queued with [`spawn`] or [`next_tick`] before.
pub fn run() -> ! {
    loop {
        drain();
        let now = Instant::now();
        while let Some(timer) = take_due_timer(now) {
            timer();
            drain();
        }
        let wait = next_due_timer().map(|due| due.saturating_duration_since(Instant::now()));
        let received = with(|l| match wait {
            Some(wait) => l.rx.recv_timeout(wait),
            // INFALLIBLE: the loop holds a sender itself, so the channel never disconnects.
            None => l.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        });
        match received {
            Ok(io) => {
                dispatch(io);
                drain();
                while let Ok(io) = with(|l| l.rx.try_recv()) {
                    dispatch(io);
                    drain();
                }
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
        }
    }
}

fn dispatch(io: Io) {
    match io {
        Io::Stdin(bytes) => {
            let paused = with(|l| {
                l.stdin_gate
                    .borrow()
                    .as_ref()
                    .is_none_or(|g| !*g.0.lock().unwrap_or_else(PoisonError::into_inner))
            });
            // A chunk read just before pause() stays in the stream's buffer in Node; here it is dropped.
            if paused {
                return;
            }
            let text = with(|l| l.decoder.borrow_mut().write(&bytes));
            if text.is_empty() {
                return;
            }
            let listeners: Vec<_> = with(|l| {
                l.stdin_listeners
                    .borrow()
                    .iter()
                    .map(|(_, f)| f.clone())
                    .collect()
            });
            for listener in listeners {
                listener(&text);
            }
        }
        Io::StdinEnd => {}
        Io::Message(message) => {
            let listeners: Vec<_> = with(|l| {
                l.message_listeners
                    .borrow()
                    .iter()
                    .map(|(_, f)| f.clone())
                    .collect()
            });
            for listener in listeners {
                listener(&message);
            }
        }
        Io::Signal(SIGWINCH) => refresh_size(),
        Io::Signal(sig) => {
            let listeners: Vec<_> = with(|l| {
                l.signal_listeners
                    .borrow()
                    .iter()
                    .filter(|(_, s, _)| *s == sig)
                    .map(|(_, _, f)| f.clone())
                    .collect()
            });
            if listeners.is_empty() {
                // Without a listener Node leaves the signal's default action, which ends the process.
                let _ = signal_hook::low_level::emulate_default_handler(sig);
                return;
            }
            for listener in listeners {
                listener();
            }
        }
    }
}

/// Listens for [`Io::Message`]s.
pub fn on_message(f: impl Fn(&serde_json::Value) + 'static) -> u64 {
    with(|l| {
        let id = l.id();
        l.message_listeners.borrow_mut().push((id, Rc::new(f)));
        id
    })
}

pub fn off_message(id: u64) {
    with(|l| l.message_listeners.borrow_mut().retain(|(i, _)| *i != id));
}

/// `process.on("uncaughtException", f)`: what an error thrown from a render or callback ends in.
pub fn set_uncaught_handler(f: impl Fn(&str) + 'static) {
    with(|l| *l.uncaught.borrow_mut() = Some(Rc::new(f)));
}

/// An error the original throws where nothing catches it: the handler, or Node's default report and exit 1.
pub fn uncaught(error: &str) {
    match with(|l| l.uncaught.borrow().clone()) {
        Some(handler) => handler(error),
        None => {
            eprintln!("{error}");
            exit(1);
        }
    }
}

// ---- process.stdin -----------------------------------------------------------------------------------------------

/// `process.stdin.on("data", f)`; the returned id removes it.
pub fn on_stdin_data(f: impl Fn(&str) + 'static) -> u64 {
    with(|l| {
        let id = l.id();
        l.stdin_listeners.borrow_mut().push((id, Rc::new(f)));
        id
    })
}

pub fn off_stdin_data(id: u64) {
    with(|l| l.stdin_listeners.borrow_mut().retain(|(i, _)| *i != id));
}

/// `process.stdin.resume()`: starts the reader thread on first use.
pub fn stdin_resume() {
    let gate = with(|l| l.stdin_gate.borrow().clone());
    let gate = match gate {
        Some(gate) => gate,
        None => {
            let gate: Gate = Arc::new((Mutex::new(false), Condvar::new()));
            with(|l| *l.stdin_gate.borrow_mut() = Some(gate.clone()));
            start_reader(gate.clone(), io_sender());
            gate
        }
    };
    *gate.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    gate.1.notify_all();
}

/// `process.stdin.pause()`.
pub fn stdin_pause() {
    if let Some(gate) = with(|l| l.stdin_gate.borrow().clone()) {
        *gate.0.lock().unwrap_or_else(PoisonError::into_inner) = false;
    }
}

fn start_reader(gate: Gate, tx: Sender<Io>) {
    std::thread::spawn(move || {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let stdin = rustix::stdio::stdin();
        let mut buf = vec![0u8; 65536];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 50_000_000,
        };
        loop {
            {
                let (flowing, wake) = &*gate;
                let mut flowing = flowing.lock().unwrap_or_else(PoisonError::into_inner);
                while !*flowing {
                    flowing = wake.wait(flowing).unwrap_or_else(PoisonError::into_inner);
                }
            }
            // Polled with a timeout so a pause() stops reading within 50 ms instead of after the next key.
            let mut fds = [PollFd::new(&stdin, PollFlags::IN)];
            match poll(&mut fds, Some(&timeout)) {
                Ok(0) | Err(rustix::io::Errno::INTR) => continue,
                Ok(_) => {}
                Err(_) => {
                    let _ = tx.send(Io::StdinEnd);
                    return;
                }
            }
            match rustix::io::read(stdin, &mut buf) {
                Ok(0) => {
                    let _ = tx.send(Io::StdinEnd);
                    return;
                }
                Ok(n) => {
                    if tx.send(Io::Stdin(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
                Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => {}
                Err(_) => {
                    let _ = tx.send(Io::StdinEnd);
                    return;
                }
            }
        }
    });
}

/// Node's `StringDecoder` for UTF-8 (`src/string_decoder.cc`): a character cut at a chunk boundary waits for the
/// next chunk; invalid bytes become U+FFFD as V8 decodes them (maximal subparts, as `from_utf8_lossy`).
#[derive(Default)]
pub struct StringDecoder {
    incomplete: Vec<u8>,
    missing: usize,
}

impl StringDecoder {
    pub fn write(&mut self, data: &[u8]) -> String {
        let mut data = data;
        let mut prepend = String::new();
        if self.missing > 0 {
            // A byte that should continue the buffered character but does not starts a new one.
            for i in 0..data.len().min(self.missing) {
                if data[i] & 0xC0 != 0x80 {
                    self.missing = 0;
                    self.incomplete.extend_from_slice(&data[..i]);
                    data = &data[i..];
                    break;
                }
            }
            let found = data.len().min(self.missing);
            self.incomplete.extend_from_slice(&data[..found]);
            data = &data[found..];
            self.missing -= found;
            if self.missing == 0 {
                prepend = String::from_utf8_lossy(&self.incomplete).into_owned();
                self.incomplete.clear();
            }
        }
        let mut buffered = 0;
        if data.last().is_some_and(|b| b & 0x80 != 0) {
            let mut i = data.len() - 1;
            loop {
                buffered += 1;
                if data[i] & 0xC0 == 0x80 {
                    if buffered >= 4 || i == 0 {
                        buffered = 0;
                        break;
                    }
                } else {
                    let needed = if data[i] & 0xE0 == 0xC0 {
                        2
                    } else if data[i] & 0xF0 == 0xE0 {
                        3
                    } else if data[i] & 0xF8 == 0xF0 {
                        4
                    } else {
                        buffered = 0;
                        break;
                    };
                    if buffered >= needed {
                        buffered = 0;
                    } else {
                        self.missing = needed - buffered;
                    }
                    break;
                }
                i -= 1;
            }
        }
        let (body, tail) = data.split_at(data.len() - buffered);
        self.incomplete.extend_from_slice(tail);
        prepend + &String::from_utf8_lossy(body)
    }
}

// ---- process.stdout ----------------------------------------------------------------------------------------------

/// `process.stdout.write(data)` on a TTY: synchronous, the whole string.
pub fn write_stdout(data: &str) {
    let mut bytes = data.as_bytes();
    while !bytes.is_empty() {
        match rustix::io::write(rustix::stdio::stdout(), bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => {}
            // The terminal is gone; nothing reports it in this slice.
            // shortcut: Node turns EIO/EPIPE into emergencyTerminalExit (exit 129); add it with the error paths.
            Err(_) => return,
        }
    }
}

fn read_size() -> Option<(u16, u16)> {
    rustix::termios::tcgetwinsize(rustix::stdio::stdout())
        .ok()
        .filter(|w| w.ws_col > 0 || w.ws_row > 0)
        .map(|w| (w.ws_col, w.ws_row))
}

/// `process.stdout.columns` and `rows`, as cached at startup and on each SIGWINCH (0 when unknown).
pub fn stdout_size() -> (u16, u16) {
    with(|l| match l.size.get() {
        Some(size) => size,
        None => {
            let size = read_size().unwrap_or((0, 0));
            l.size.set(Some(size));
            size
        }
    })
}

/// Node's `WriteStream._refreshSize`: `resize` only when the size changed.
fn refresh_size() {
    let old = stdout_size();
    let Some(new) = read_size() else { return };
    if new == old {
        return;
    }
    with(|l| l.size.set(Some(new)));
    let listeners: Vec<_> = with(|l| {
        l.resize_listeners
            .borrow()
            .iter()
            .map(|(_, f)| f.clone())
            .collect()
    });
    for listener in listeners {
        listener();
    }
}

/// `process.stdout.on("resize", f)`.
pub fn on_resize(f: impl Fn() + 'static) -> u64 {
    with(|l| {
        let id = l.id();
        l.resize_listeners.borrow_mut().push((id, Rc::new(f)));
        id
    })
}

pub fn off_resize(id: u64) {
    with(|l| l.resize_listeners.borrow_mut().retain(|(i, _)| *i != id));
}

// ---- signals and exit --------------------------------------------------------------------------------------------

/// Starts the signal thread once: SIGWINCH for the size cache, SIGTERM and SIGHUP for listeners.
pub fn start_signals() -> std::io::Result<()> {
    if with(|l| l.signals_started.replace(true)) {
        return Ok(());
    }
    let mut signals = signal_hook::iterator::Signals::new([SIGWINCH, SIGTERM, SIGHUP])?;
    let tx = io_sender();
    std::thread::spawn(move || {
        for sig in signals.forever() {
            if tx.send(Io::Signal(sig)).is_err() {
                return;
            }
        }
    });
    Ok(())
}

/// `process.on(signal, f)`, or `process.prependListener` when `prepend`.
pub fn on_signal(sig: i32, prepend: bool, f: impl Fn() + 'static) -> u64 {
    with(|l| {
        let id = l.id();
        let entry = (id, sig, Rc::new(f) as Rc<dyn Fn()>);
        let mut listeners = l.signal_listeners.borrow_mut();
        if prepend {
            listeners.insert(0, entry);
        } else {
            listeners.push(entry);
        }
        id
    })
}

pub fn off_signal(id: u64) {
    with(|l| l.signal_listeners.borrow_mut().retain(|(i, _, _)| *i != id));
}

/// `process.kill(process.pid, signal)`, best effort.
pub fn kill_self(sig: i32) {
    if let Some(signal) = rustix::process::Signal::from_named_raw(sig) {
        let _ = rustix::process::kill_process(rustix::process::getpid(), signal);
    }
}

/// `process.on("exit", f)`.
pub fn on_exit(f: impl Fn() + 'static) -> u64 {
    with(|l| {
        let id = l.id();
        l.exit_listeners.borrow_mut().push((id, Rc::new(f)));
        id
    })
}

pub fn off_exit(id: u64) {
    with(|l| l.exit_listeners.borrow_mut().retain(|(i, _)| *i != id));
}

/// What `process.exit` does before the process ends: the `exit` listeners, then the tty mode reset.
pub fn run_exit_hooks() {
    let listeners: Vec<_> = with(|l| {
        l.exit_listeners
            .borrow_mut()
            .drain(..)
            .map(|(_, f)| f)
            .collect()
    });
    for listener in listeners {
        listener();
    }
    set_raw_mode(false);
}

/// `process.exit(code)`: the `exit` listeners run, the tty mode is reset, and the process ends.
pub fn exit(code: i32) -> ! {
    run_exit_hooks();
    std::process::exit(code)
}

// ---- raw mode ----------------------------------------------------------------------------------------------------

/// The termios libuv's `uv_tty_set_mode(UV_TTY_MODE_RAW)` makes from `original`. Unlike `cfmakeraw` it keeps
/// `OPOST` (with `ONLCR`), so a written `\r\n` reaches a pty as `\r\r\n` (research/tui.md section 4, trap 14).
pub fn libuv_raw_mode(original: &rustix::termios::Termios) -> rustix::termios::Termios {
    use rustix::termios::{ControlModes, InputModes, LocalModes, OutputModes, SpecialCodeIndex};
    let mut raw = original.clone();
    raw.input_modes -= InputModes::BRKINT
        | InputModes::ICRNL
        | InputModes::INPCK
        | InputModes::ISTRIP
        | InputModes::IXON;
    raw.output_modes |= OutputModes::ONLCR;
    raw.control_modes |= ControlModes::CS8;
    raw.local_modes -=
        LocalModes::ECHO | LocalModes::ICANON | LocalModes::IEXTEN | LocalModes::ISIG;
    raw.special_codes[SpecialCodeIndex::VMIN] = 1;
    raw.special_codes[SpecialCodeIndex::VTIME] = 0;
    raw
}

/// `process.stdin.setRawMode(raw)`, applied with `TCSADRAIN` as libuv does. Errors are dropped: a stdin that is no
/// tty has no mode to set.
pub fn set_raw_mode(raw: bool) {
    use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};
    let stdin = rustix::stdio::stdin();
    with(|l| {
        let mut original = l.original_mode.borrow_mut();
        if raw {
            if original.is_none() {
                let Ok(current) = tcgetattr(stdin) else {
                    return;
                };
                *original = Some(current);
            }
            if let Some(o) = original.as_ref() {
                let _ = tcsetattr(stdin, OptionalActions::Drain, &libuv_raw_mode(o));
            }
        } else if let Some(o) = original.take() {
            let _ = tcsetattr(stdin, OptionalActions::Drain, &o);
        }
    });
}

/// `process.stdin.isRaw`.
pub fn is_raw() -> bool {
    with(|l| l.original_mode.borrow().is_some())
}

/// Runs ticks, tasks and due timers for `ms` of wall time, without I/O: the loop as unit tests drive it.
#[cfg(test)]
pub(crate) fn run_for(ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        drain();
        let now = Instant::now();
        while let Some(timer) = take_due_timer(now) {
            timer();
            drain();
        }
        if now >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_decoder_waits_for_split_characters() {
        let mut d = StringDecoder::default();
        // "é" (C3 A9) and "😀" (F0 9F 98 80) cut at every byte.
        assert_eq!(d.write(b"a\xc3"), "a");
        assert_eq!(d.write(b"\xa9\xf0\x9f"), "é");
        assert_eq!(d.write(b"\x98"), "");
        assert_eq!(d.write(b"\x80b"), "😀b");
    }

    #[test]
    fn string_decoder_replaces_invalid_bytes() {
        let mut d = StringDecoder::default();
        // A lead byte followed by a non-continuation byte: the lead alone is invalid.
        assert_eq!(d.write(b"\xe2"), "");
        assert_eq!(d.write(b"x"), "\u{fffd}x");
        // A lone continuation byte at the end is not buffered.
        assert_eq!(d.write(b"\x80"), "\u{fffd}");
        // An impossible lead byte at the end is not buffered either.
        assert_eq!(d.write(b"\xff"), "\u{fffd}");
        // Overlong encodings: each byte of the maximal subpart is its own replacement, as in V8.
        assert_eq!(d.write(b"\xc0\xafz"), "\u{fffd}\u{fffd}z");
    }

    #[test]
    fn raw_mode_matches_libuv_on_a_pty() -> Result<(), Box<dyn std::error::Error>> {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        use rustix::termios::{
            ControlModes, InputModes, LocalModes, OptionalActions, OutputModes, SpecialCodeIndex,
            tcgetattr, tcsetattr,
        };
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let slave = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name.to_str()?)?;
        let cooked = tcgetattr(&slave)?;
        tcsetattr(&slave, OptionalActions::Drain, &libuv_raw_mode(&cooked))?;
        let raw = tcgetattr(&slave)?;
        // The flags Node's setRawMode(true) leaves on a macOS pty (checked with the original, see the report).
        assert!(
            raw.output_modes
                .contains(OutputModes::OPOST | OutputModes::ONLCR)
        );
        assert!(raw.control_modes.contains(ControlModes::CS8));
        assert!(!raw.local_modes.intersects(
            LocalModes::ECHO | LocalModes::ICANON | LocalModes::IEXTEN | LocalModes::ISIG
        ));
        assert!(!raw.input_modes.intersects(
            InputModes::BRKINT
                | InputModes::ICRNL
                | InputModes::INPCK
                | InputModes::ISTRIP
                | InputModes::IXON
        ));
        // What raw mode does not touch stays (IXANY, IMAXBEL, ECHOE, ...).
        assert_eq!(
            raw.input_modes & InputModes::IXANY,
            cooked.input_modes & InputModes::IXANY
        );
        assert_eq!(raw.special_codes[SpecialCodeIndex::VMIN], 1);
        assert_eq!(raw.special_codes[SpecialCodeIndex::VTIME], 0);
        Ok(())
    }

    #[test]
    fn a_message_batch_is_one_turn_before_a_throttled_render() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let l = log.clone();
        let id = on_message(move |m| {
            for event in m.as_array().into_iter().flatten() {
                l.borrow_mut()
                    .push(event.as_str().unwrap_or("").to_string());
            }
            // What requestRender does: a tick, then a timer.
            let l2 = l.clone();
            next_tick(move || {
                let l3 = l2.clone();
                set_timeout(0.0, move || l3.borrow_mut().push("render".into()));
            });
        });
        dispatch(Io::Message(serde_json::json!([
            "message_start",
            "message_update"
        ])));
        drain();
        off_message(id);
        dispatch(Io::Message(serde_json::json!(["ignored"])));
        run_for(5);
        assert_eq!(*log.borrow(), ["message_start", "message_update", "render"]);
    }

    #[test]
    fn intervals_rearm_until_cleared_from_inside() {
        let count = Rc::new(Cell::new(0));
        let handle: Rc<RefCell<Option<Interval>>> = Rc::default();
        let (c, h) = (count.clone(), handle.clone());
        *handle.borrow_mut() = Some(set_interval(5.0, move || {
            c.set(c.get() + 1);
            if c.get() == 3
                && let Some(i) = h.borrow().as_ref()
            {
                clear_interval(i);
            }
        }));
        run_for(60);
        assert_eq!(count.get(), 3);
    }

    #[test]
    fn microtasks_after_ticks_and_timers_in_order() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let l = log.clone();
        set_timeout(5.0, move || l.borrow_mut().push("timer 5"));
        let l = log.clone();
        set_timeout(1.0, move || l.borrow_mut().push("timer 1"));
        let l = log.clone();
        let cancelled = set_timeout(2.0, move || l.borrow_mut().push("cancelled"));
        clear_timeout(cancelled);
        let l = log.clone();
        spawn(async move {
            l.borrow_mut().push("task start");
            let l2 = l.clone();
            next_tick(move || l2.borrow_mut().push("tick from task"));
            yield_now().await;
            l.borrow_mut().push("task after yield");
            sleep(3.0).await;
            l.borrow_mut().push("task after sleep");
        });
        let l = log.clone();
        next_tick(move || l.borrow_mut().push("tick"));
        drain();
        assert_eq!(
            *log.borrow(),
            ["task start", "tick from task", "tick", "task after yield"]
        );
        let deadline = Instant::now() + Duration::from_millis(50);
        while Instant::now() < deadline {
            let now = Instant::now();
            while let Some(timer) = take_due_timer(now) {
                timer();
                drain();
            }
        }
        assert_eq!(
            log.borrow()[4..],
            ["timer 1", "task after sleep", "timer 5"]
        );
    }
}
