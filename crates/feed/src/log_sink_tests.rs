use super::*;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};

/// A sink that says it holds a write, blocks until told to go on, then
/// records what it got.
struct Gate {
    held: Sender<()>,
    open: Receiver<()>,
    got: Arc<Mutex<Vec<u8>>>,
}

/// A log sink whose writer already holds `line 0` at a closed [`Gate`], so
/// exactly `capacity` more lines fit; the gate's opener; and what it wrote.
fn stuck(capacity: usize) -> (LogSink, Sender<()>, Arc<Mutex<Vec<u8>>>) {
    let (held, holds) = channel();
    let (opener, open) = channel();
    let got = Arc::new(Mutex::new(Vec::new()));
    let gate = Gate {
        held,
        open,
        got: Arc::clone(&got),
    };
    let sink = LogSink::spawn(gate, capacity);
    line(&sink, "line 0\n");
    holds
        .recv_timeout(Duration::from_secs(5))
        .expect("the writer takes line 0");
    (sink, opener, got)
}

impl Write for Gate {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = self.held.send(());
        let _ = self.open.recv();
        self.got.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A sink that refuses its first write and takes every later one.
struct FailsOnce {
    failed: bool,
    got: Arc<Mutex<Vec<u8>>>,
}

impl Write for FailsOnce {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !std::mem::replace(&mut self.failed, true) {
            return Err(std::io::Error::other("the sink hiccuped"));
        }
        self.got.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn line(sink: &LogSink, text: &str) {
    sink.line().write_all(text.as_bytes()).unwrap();
}

fn text(got: &Arc<Mutex<Vec<u8>>>) -> String {
    String::from_utf8(got.lock().unwrap().clone()).unwrap()
}

fn dropped_in(text: &str) -> usize {
    text.lines()
        .filter_map(|l| l.strip_prefix("quantick: "))
        .filter_map(|l| l.split(' ').next()?.parse::<usize>().ok())
        .sum()
}

#[test]
fn a_stuck_sink_never_holds_the_caller_and_the_gap_is_announced_where_it_is() {
    let (sink, open, got) = stuck(2);
    let started = Instant::now();
    for n in 1..10 {
        line(&sink, &format!("line {n}\n"));
    }
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "nine lines into a sink that writes nothing must not wait on it"
    );
    // Every write the gate lets through costs one token.
    for _ in 0..256 {
        let _ = open.send(());
    }
    // Wait out the backlog without announcing it: the next line is the
    // one that carries the gap.
    let deadline = Instant::now() + Duration::from_secs(5);
    while sink.counts.pending.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    line(&sink, "after\n");
    assert!(sink.drain(Duration::from_secs(5)));
    let text = text(&got);
    // Walk the output: each notice stands exactly where its gap is, so
    // after it the next line written is the one past the lines it counts.
    let mut next = 0;
    for line in text.lines() {
        if let Some(index) = line.strip_prefix("line ") {
            assert_eq!(index, next.to_string(), "a line out of place: {text}");
            next += 1;
        } else if line == "after" {
            assert_eq!(next, 10, "every line before it written or counted: {text}");
        } else {
            assert!(line.ends_with("the log sink fell 2 lines behind"), "{text}");
            next += dropped_in(line);
        }
    }
    assert!(
        text.ends_with("lines behind\nafter\n"),
        "a gap sits right before after: {text}"
    );
}

#[test]
fn a_gap_no_later_line_carries_is_announced_on_drain() {
    let (sink, open, got) = stuck(1);
    for n in 1..5 {
        line(&sink, &format!("line {n}\n"));
    }
    for _ in 0..256 {
        let _ = open.send(());
    }
    assert!(sink.drain(Duration::from_secs(5)));
    let text = text(&got);
    let kept = text.lines().filter(|l| l.starts_with("line ")).count();
    assert!(text.ends_with("lines behind\n"), "{text}");
    assert_eq!(kept + dropped_in(&text), 5, "{text}");
}

#[test]
fn a_failed_write_loses_that_line_and_no_other() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = LogSink::spawn(
        FailsOnce {
            failed: false,
            got: Arc::clone(&got),
        },
        8,
    );
    line(&sink, "lost\n");
    assert!(sink.drain(Duration::from_secs(5)));
    line(&sink, "kept\n");
    assert!(
        sink.drain(Duration::from_secs(5)),
        "nothing left pending behind the failure"
    );
    assert_eq!(text(&got), "kept\n");
}

#[test]
fn lines_keep_their_order_and_drain_waits_for_them() {
    let got = Arc::new(Mutex::new(Vec::new()));
    struct Shared(Arc<Mutex<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let sink = LogSink::spawn(Shared(Arc::clone(&got)), 64);
    for n in 0..50 {
        line(&sink, &format!("{n}\n"));
    }
    assert!(sink.drain(Duration::from_secs(5)));
    let expected: String = (0..50).map(|n| format!("{n}\n")).collect();
    assert_eq!(text(&got), expected);
}

#[test]
fn a_line_in_the_file_loses_its_terminal_codes_and_no_text() {
    for (console, file) in [
        ("plain [m] text\n", "plain [m] text\n"),
        (
            "\u{1b}[2m12:00\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m up\n",
            "12:00  INFO up\n",
        ),
        (
            "bridge \u{1b}[2Jcleared\u{1b}[K more\n",
            "bridge cleared more\n",
        ),
        ("cut \u{1b}[31\n", "cut \n"),
        ("lone \u{1b}escape\u{1b}", "lone escape"),
    ] {
        let plain = without_colours(console.as_bytes());
        assert_eq!(String::from_utf8(plain).unwrap(), file, "{console:?}");
    }
}
