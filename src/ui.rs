//! Everything you see: colors, spinners, live step lines, the chat rows and markdown.
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn color() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
}

pub fn paint(code: &str, s: &str) -> String {
    if color() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
}
pub fn crema(s: &str) -> String { paint("38;5;180", s) }
pub fn roast(s: &str) -> String { paint("38;5;130", s) }
pub fn dim(s: &str) -> String { paint("2", s) }
pub fn bold(s: &str) -> String { paint("1", s) }
pub fn red(s: &str) -> String { paint("38;5;167", s) }
pub fn green(s: &str) -> String { paint("38;5;108", s) }
/// A small pill, e.g. ` jev `.
pub fn badge(s: &str) -> String { paint("48;5;94;38;5;230;1", &format!(" {s} ")) }

pub fn note(s: &str) { eprintln!("  {}", dim(s)); }
pub fn warn(s: &str) { eprintln!("  {} {s}", red("✗")); }

pub const WORDS: [&str; 5] = ["brewing", "caffeinating", "dripping", "energizing", "drinking"];

/// The thinking word, on one clock for the whole session so it keeps cycling across calls.
fn word() -> &'static str {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    WORDS[(T0.get_or_init(Instant::now).elapsed().as_millis() / 1800) as usize % WORDS.len()]
}

/// Where we are ("shot 1/2"), shown in the status line.
static CONTEXT: Mutex<String> = Mutex::new(String::new());
pub fn context(s: &str) {
    *CONTEXT.lock().unwrap() = s.to_string();
}

/// Set by Ctrl-C while a request runs: finish the current step, then stop.
pub static CANCEL: AtomicBool = AtomicBool::new(false);
pub fn cancelled() -> bool {
    CANCEL.load(Ordering::Relaxed)
}
const FRAMES: [&str; 6] = ["◜", "◠", "◝", "◞", "◡", "◟"];

fn width() -> usize {
    crate::tiles::cols().unwrap_or(100).max(40)
}

/// Cut an unstyled string to `n` terminal cells.
pub fn cut(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = crate::tiles::cells(c);
        if w + cw > n {
            out.push('…');
            break;
        }
        w += cw;
        out.push(c);
    }
    out
}

pub fn secs(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 10.0 { format!("{s:.1}s") } else if s < 90.0 { format!("{s:.0}s") } else { format!("{}m{:02}s", s as u64 / 60, s as u64 % 60) }
}

/// Latest output line of whatever is running, shown beside its spinner.
static LIVE: Mutex<String> = Mutex::new(String::new());
pub fn live(line: &str) {
    let l = line.trim();
    if !l.is_empty() {
        *LIVE.lock().unwrap() = l.to_string();
    }
}

/// Spin while `f` runs. The line goes to the chat bar's status row when the bar is up
/// (`inline == false`), otherwise it's redrawn in place in the chat.
fn spin<T>(paint_line: impl Fn(usize, Duration) -> String + Send + 'static, inline: bool, f: impl FnOnce() -> T) -> T {
    if !std::io::stderr().is_terminal() {
        return f();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let start = Instant::now();
    QUIET.store(false, Ordering::Relaxed);
    let h = std::thread::spawn(move || {
        let mut i = 0usize;
        while !s2.load(Ordering::Relaxed) {
            let line = paint_line(i, start.elapsed());
            if inline && QUIET.load(Ordering::Relaxed) {
                // text is streaming into the chat; stay out of its way
            } else if inline {
                eprint!("\r\x1b[2K{line}");
                let _ = std::io::stderr().flush();
            } else {
                crate::tiles::status(&line);
            }
            i += 1;
            std::thread::sleep(Duration::from_millis(90));
        }
        if inline && !QUIET.load(Ordering::Relaxed) {
            eprint!("\r\x1b[2K");
            let _ = std::io::stderr().flush();
        } else if !inline {
            crate::tiles::status("");
        }
    });
    let out = f();
    stop.store(true, Ordering::Relaxed);
    let _ = h.join();
    out
}

/// Thinking: cycles brewing · caffeinating · dripping · energizing · drinking.
pub fn brew<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let what = what.to_string();
    spin(
        move |i, t| {
            let ctx = CONTEXT.lock().unwrap().clone();
            let ctx = if ctx.is_empty() { String::new() } else { format!(" · {ctx}") };
            if cancelled() {
                return format!(" {} {}", red(FRAMES[i % FRAMES.len()]), dim("stopping after this step…"));
            }
            format!(" {} {}{}", roast(FRAMES[i % FRAMES.len()]), crema(&format!("{}…", word())), dim(&format!("  {what}{ctx} · {}", secs(t))))
        },
        !crate::tiles::on(),
        f,
    )
}

/// One tool call as a live line: spinner + live output tail, then ✓/✗, a short note and its duration.
/// `note(output, ok)` describes the result (e.g. "+3 −1"); failures also show the output's last lines.
pub fn step(name: &str, detail: &str, f: impl FnOnce() -> (String, bool), note: impl FnOnce(&str, bool) -> String) -> String {
    *LIVE.lock().unwrap() = String::new();
    let w = width();
    let d = cut(&detail.replace('\n', " "), w.saturating_sub(26).min(72));
    let (n2, d2) = (name.to_string(), d.clone());
    let start = Instant::now();
    let (out, ok) = spin(
        move |i, t| {
            let tail = LIVE.lock().unwrap().clone();
            let used: usize = d2.chars().map(crate::tiles::cells).sum::<usize>() + 22;
            let room = w.saturating_sub(used);
            let tail = if tail.is_empty() || room < 10 { String::new() } else { format!("  {}", dim(&cut(&crate::tiles::strip(&tail), room))) };
            format!("    {} {} {d2}{tail}  {}", roast(FRAMES[i % FRAMES.len()]), crema(&format!("{n2:<6}")), dim(&secs(t)))
        },
        true,
        f,
    );
    let mark = if ok { green("✓") } else { red("✗") };
    let n = note(&out, ok);
    let n = if n.is_empty() { String::new() } else if ok { format!("  {}", crema(&n)) } else { format!("  {}", red(&n)) };
    eprintln!("    {mark} {} {d}{n}  {}", crema(&format!("{name:<6}")), dim(&secs(start.elapsed())));
    if !ok {
        let tail: Vec<&str> = out.lines().map(str::trim_end).filter(|l| !l.trim().is_empty() && !l.starts_with("[exit")).collect();
        for l in &tail[tail.len().saturating_sub(3)..] {
            eprintln!("      {} {}", red("│"), dim(&cut(&crate::tiles::strip(l), w.saturating_sub(10))));
        }
    }
    out
}

/// A line from Jev in the chat: `  jev  text`.
pub fn jev(text: &str) {
    eprintln!("  {} {}", badge("jev"), dim(text));
}

/// Keys typed while a request runs. Ctrl-C stops the request (twice leaves); other keys
/// feed `confirm`. Polls the tty (VMIN=0, VTIME=1) so it never steals input after the run.
static KEYS: Mutex<Option<std::sync::mpsc::Receiver<u8>>> = Mutex::new(None);
static READING: AtomicBool = AtomicBool::new(false);
static READER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

fn stty(args: &[&str]) {
    if let Ok(tty) = std::fs::File::open("/dev/tty") {
        let _ = std::process::Command::new("stty").args(args).stdin(tty).status();
    }
}

pub fn keys_begin() {
    if !std::io::stdin().is_terminal() {
        return;
    }
    stty(&["-icanon", "-echo", "-isig", "min", "0", "time", "1"]);
    let (tx, rx) = std::sync::mpsc::channel();
    *KEYS.lock().unwrap() = Some(rx);
    READING.store(true, Ordering::Relaxed);
    *READER.lock().unwrap() = Some(std::thread::spawn(move || {
        use std::io::Read;
        let mut b = [0u8; 1];
        while READING.load(Ordering::Relaxed) {
            match std::io::stdin().lock().read(&mut b) {
                Ok(1) if b[0] == 3 => {
                    if CANCEL.swap(true, Ordering::Relaxed) {
                        keys_restore();
                        crate::tiles::disable();
                        eprintln!("\n{}", dim("  see you next cup."));
                        std::process::exit(130);
                    }
                }
                Ok(1) => {
                    let _ = tx.send(b[0]);
                }
                _ => {}
            }
        }
    }));
}

fn keys_restore() {
    stty(&["icanon", "echo", "isig", "min", "1", "time", "0"]);
}

pub fn keys_end() {
    if !READING.swap(false, Ordering::Relaxed) {
        return;
    }
    if let Some(h) = READER.lock().unwrap().take() {
        let _ = h.join();
    }
    *KEYS.lock().unwrap() = None;
    keys_restore();
}

/// y/N prompt. Uses the key reader during a run; plain stdin otherwise. Non-interactive → false.
pub fn confirm(q: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("    {} {q} {} ", roast("?"), dim("[y/N]"));
    let _ = std::io::stderr().flush();
    if let Some(rx) = KEYS.lock().unwrap().as_ref() {
        while rx.try_recv().is_ok() {} // drop anything typed earlier
        loop {
            if cancelled() {
                eprintln!();
                return false;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(b'y' | b'Y') => {
                    eprintln!("{}", green("yes"));
                    return true;
                }
                Ok(b'n' | b'N' | b'\r' | b'\n' | 27) => {
                    eprintln!("{}", red("no"));
                    return false;
                }
                _ => {}
            }
        }
    }
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).is_ok() && s.trim().eq_ignore_ascii_case("y")
}

/// Steam curling up off the cup, then settling.
pub fn steam(lines: &[String]) {
    let tty = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let frames = ["  ·  ", "  ( ", " ) ) ", " ( ( ", "  ) )", " ( ( ", "  ) )"];
    let mut e = std::io::stderr().lock();
    if !tty {
        for l in lines {
            let _ = writeln!(e, "{l}");
        }
        return;
    }
    for f in 0..frames.len() {
        if f > 0 {
            let _ = write!(e, "\x1b[{}A", lines.len() + 2);
        }
        let _ = writeln!(e, "\x1b[2K   {}", dim(frames[f]));
        let _ = writeln!(e, "\x1b[2K   {}", dim(frames[f.saturating_sub(1)]));
        for l in lines {
            let _ = writeln!(e, "\x1b[2K{l}");
        }
        let _ = e.flush();
        std::thread::sleep(Duration::from_millis(110));
    }
}

/// Your message, echoed into the chat as a highlighted row.
pub fn user_msg(text: &str) {
    let w = width();
    eprintln!();
    for (i, l) in text.lines().enumerate() {
        let lead = if i == 0 { "›" } else { " " };
        let body = format!(" {lead} {l}");
        let n: usize = body.chars().map(crate::tiles::cells).sum();
        let pad = " ".repeat(w.saturating_sub(n + 1));
        eprintln!("{}", paint("48;5;236;38;5;223", &format!("{body}{pad}")));
    }
    eprintln!();
}

/// How streamed text is shown: the reply (markdown, wrapped) or the barista thinking aloud (dim).
#[derive(Clone, Copy, PartialEq)]
pub enum Voice {
    Answer,
    Aside,
}

/// Renders a token stream line by line as it arrives.
pub struct Stream {
    voice: Voice,
    buf: String,
    started: bool,
    fence: bool,
    shown: usize,
}

const ASIDE_LINES: usize = 6;

/// The "☕ espresso" reply header shows once per request.
static HEADER: AtomicBool = AtomicBool::new(false);
pub fn new_request() {
    HEADER.store(false, Ordering::Relaxed);
}

impl Stream {
    pub fn new(voice: Voice) -> Stream {
        Stream { voice, buf: String::new(), started: false, fence: false, shown: 0 }
    }

    pub fn push(&mut self, t: &str) {
        if !self.started {
            if self.voice == Voice::Answer {
                quiet();
                if !HEADER.swap(true, Ordering::Relaxed) {
                    eprintln!("\n  {} {}", roast("☕"), bold(&crema("espresso")));
                }
            }
            self.started = true;
        }
        self.buf.push_str(t);
        while let Some(i) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=i).collect();
            self.line(line.trim_end_matches(['\n', '\r']));
        }
    }

    pub fn finish(&mut self) {
        if !self.buf.is_empty() {
            let rest = std::mem::take(&mut self.buf);
            self.line(&rest);
        }
        if self.voice == Voice::Answer && self.started {
            eprintln!();
        }
    }

    fn line(&mut self, l: &str) {
        match self.voice {
            Voice::Aside => {
                if l.trim().is_empty() || l.trim_start().to_uppercase().starts_with("VERDICT:") {
                    return;
                }
                self.shown += 1;
                if self.shown <= ASIDE_LINES {
                    quiet();
                    eprintln!("    {}", dim(&cut(l.trim(), width().saturating_sub(8))));
                } else if self.shown == ASIDE_LINES + 1 {
                    eprintln!("    {}", dim("…"));
                }
            }
            Voice::Answer => {
                for out in render(l, &mut self.fence, width()) {
                    eprintln!("{out}");
                }
            }
        }
    }
}

/// Stop drawing the inline spinner (text is flowing); `spin` re-arms it on its next call.
static QUIET: AtomicBool = AtomicBool::new(false);
fn quiet() {
    if !QUIET.swap(true, Ordering::Relaxed) && !crate::tiles::on() && std::io::stderr().is_terminal() {
        eprint!("\r\x1b[2K");
    }
}

/// One markdown line → one or more terminal lines (wrapped to `w`).
pub fn render(line: &str, fence: &mut bool, w: usize) -> Vec<String> {
    let t = line.trim_start();
    if let Some(lang) = t.strip_prefix("```") {
        *fence = !*fence;
        return vec![if *fence { format!("  {}", dim(&format!("╭─ {}", if lang.is_empty() { "code" } else { lang.trim() }))) } else { format!("  {}", dim("╰─")) }];
    }
    if *fence {
        return vec![format!("  {} {}", dim("│"), paint("38;5;180", &cut(line, w.saturating_sub(6))))];
    }
    if t.is_empty() {
        return vec![String::new()];
    }
    if t.chars().all(|c| c == '-' || c == '*' || c == '_') && t.len() >= 3 {
        return vec![format!("  {}", dim(&"─".repeat(w.saturating_sub(4).min(60))))];
    }
    if let Some(h) = t.strip_prefix("### ").or(t.strip_prefix("## ")).or(t.strip_prefix("# ")) {
        return vec![format!("  {}", bold(&crema(h)))];
    }
    let indent = " ".repeat((line.len() - t.len()).min(8));
    let (lead, body, hang) = if let Some(b) = t.strip_prefix("- ").or(t.strip_prefix("* ")) {
        (format!("{indent}{} ", roast("•")), b, indent.len() + 2)
    } else if let Some(b) = t.strip_prefix("> ") {
        (format!("{} ", dim("▎")), b, 2)
    } else if let Some(dot) = t.find(". ").filter(|&i| i > 0 && i < 4 && t[..i].chars().all(|c| c.is_ascii_digit())) {
        (format!("{indent}{} ", roast(&t[..=dot])), &t[dot + 2..], indent.len() + dot + 2)
    } else {
        (indent.clone(), t, indent.len())
    };
    let quote = t.starts_with("> ");
    wrap(body, w.saturating_sub(4 + hang))
        .iter()
        .enumerate()
        .map(|(i, seg)| {
            let seg = if quote { dim(seg) } else { inline(seg) };
            if i == 0 { format!("  {lead}{seg}") } else { format!("  {}{seg}", " ".repeat(hang)) }
        })
        .collect()
}

/// Greedy word wrap by terminal cells.
fn wrap(s: &str, w: usize) -> Vec<String> {
    let w = w.max(20);
    let mut lines = vec![String::new()];
    let mut n = 0;
    for word in s.split(' ') {
        let ww: usize = word.chars().map(crate::tiles::cells).sum();
        if n > 0 && n + 1 + ww > w {
            lines.push(String::new());
            n = 0;
        }
        let cur = lines.last_mut().unwrap();
        if n > 0 {
            cur.push(' ');
            n += 1;
        }
        cur.push_str(word);
        n += ww;
    }
    lines
}

/// **bold**, `code`, [text](url)
fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**") {
            if let Some(end) = r.find("**") {
                out.push_str(&bold(&r[..end]));
                rest = &r[end + 2..];
                continue;
            }
        }
        if let Some(r) = rest.strip_prefix('`') {
            if let Some(end) = r.find('`') {
                out.push_str(&paint("38;5;180", &r[..end]));
                rest = &r[end + 1..];
                continue;
            }
        }
        if let Some(r) = rest.strip_prefix('[') {
            if let Some((text, after)) = r.split_once("](") {
                if let Some(end) = after.find(')').filter(|_| !text.contains(']')) {
                    out.push_str(&format!("{} {}", paint("4", text), dim(&format!("({})", &after[..end]))));
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renders_markdown_plain_when_no_color() {
        std::env::set_var("NO_COLOR", "1");
        let mut f = false;
        assert_eq!(render("# Hi", &mut f, 80), vec!["  Hi"]);
        assert_eq!(render("- **a** `b`", &mut f, 80), vec!["  • a b"]);
        assert_eq!(render("2. see [docs](https://x.y)", &mut f, 80), vec!["  2. see docs (https://x.y)"]);
        assert_eq!(render("```rust", &mut f, 80), vec!["  ╭─ rust"]);
        assert!(f);
        assert_eq!(render("let x = 1;", &mut f, 80), vec!["  │ let x = 1;"]);
        render("```", &mut f, 80);
        assert!(!f);
        // wraps with a hanging indent under the bullet
        let w = render("- one two three four five six seven eight nine ten eleven twelve", &mut f, 30);
        assert!(w.len() > 1 && w[1].starts_with("    "), "{w:?}");
        assert_eq!(cut("hello world", 5), "hello…");
        assert_eq!(secs(Duration::from_millis(1234)), "1.2s");
    }
}
