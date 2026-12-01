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
    let h = std::thread::spawn(move || {
        let mut i = 0usize;
        while !s2.load(Ordering::Relaxed) {
            let line = paint_line(i, start.elapsed());
            if inline {
                eprint!("\r\x1b[2K{line}");
                let _ = std::io::stderr().flush();
            } else {
                crate::tiles::status(&line);
            }
            i += 1;
            std::thread::sleep(Duration::from_millis(90));
        }
        if inline {
            eprint!("\r\x1b[2K");
            let _ = std::io::stderr().flush();
        } else {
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

/// One tool call as a live line: spinner + live output tail, then ✓/✗ with its duration.
pub fn step(name: &str, detail: &str, f: impl FnOnce() -> (String, bool)) -> String {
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
    eprintln!("    {mark} {} {d}  {}", crema(&format!("{name:<6}")), dim(&secs(start.elapsed())));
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

/// Types text out like it's being poured. Instant when piped or NO_COLOR.
pub fn pour(text: &str) {
    let mut o = std::io::stdout().lock();
    if !std::io::stdout().is_terminal() || std::env::var_os("NO_COLOR").is_some() {
        let _ = writeln!(o, "{text}");
        return;
    }
    // ~1.5s total regardless of length
    let n = text.chars().filter(|c| !c.is_whitespace()).count().max(1);
    let per = Duration::from_micros((1_500_000 / n as u64).clamp(150, 6_000));
    let mut esc = false;
    for c in text.chars() {
        let _ = write!(o, "{c}");
        if c == '\x1b' {
            esc = true;
        } else if esc {
            esc = !c.is_ascii_alphabetic();
        } else if !c.is_whitespace() {
            let _ = o.flush();
            std::thread::sleep(per);
        }
    }
    let _ = writeln!(o);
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

/// The reply: a small header, then light markdown, poured out.
pub fn answer(text: &str) {
    eprintln!("\n  {} {}", roast("☕"), bold(&crema("espresso")));
    pour(&markdown(text.trim()));
}

/// Just enough markdown for a terminal: headers, bullets, **bold**, `code`, fenced blocks.
pub fn markdown(src: &str) -> String {
    let mut out = Vec::new();
    let mut fence = false;
    for line in src.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            out.push(format!("  {}", paint("38;5;180", line)));
            continue;
        }
        let l = if let Some(h) = t.strip_prefix("### ").or(t.strip_prefix("## ")).or(t.strip_prefix("# ")) {
            bold(&crema(h))
        } else if let Some(b) = t.strip_prefix("- ").or(t.strip_prefix("* ")) {
            let indent = &line[..line.len() - t.len()];
            format!("{indent}{} {}", roast("•"), inline(b))
        } else {
            inline(line)
        };
        out.push(format!("  {l}"));
    }
    out.join("\n")
}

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
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn markdown_plain_when_no_color() {
        std::env::set_var("NO_COLOR", "1");
        assert_eq!(super::markdown("# Hi\n- **a** `b`\n```\nx\n```"), "  Hi\n  • a b\n  x");
        assert_eq!(super::cut("hello world", 5), "hello…");
        assert_eq!(super::secs(std::time::Duration::from_millis(1234)), "1.2s");
    }
}
