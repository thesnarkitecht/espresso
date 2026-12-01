use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn color() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
}

pub fn paint(code: &str, s: &str) -> String {
    if color() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn crema(s: &str) -> String {
    paint("38;5;180", s)
}
pub fn roast(s: &str) -> String {
    paint("38;5;130", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
}
pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}

pub fn note(s: &str) {
    eprintln!("{}", dim(s));
}
pub fn warn(s: &str) {
    eprintln!("{} {s}", red("✗"));
}

/// A tool / step line: `  ▸ label detail`
pub fn step(label: &str, detail: &str) {
    let d: String = detail.replace('\n', " ").chars().take(100).collect();
    eprintln!("  {} {} {}", roast("▸"), crema(label), dim(&d));
}

pub const WORDS: [&str; 5] = ["brewing", "caffeinating", "dripping", "energizing", "drinking"];

/// Runs `f` while a spinner cycles the thinking words on stderr.
pub fn brew<T>(who: &str, f: impl FnOnce() -> T) -> T {
    if crate::tiles::on() {
        return brew_tiled(who, f);
    }
    if !std::io::stderr().is_terminal() {
        return f();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let who = who.to_string();
    let h = std::thread::spawn(move || {
        let frames = ["◜", "◠", "◝", "◞", "◡", "◟"];
        let mut i = 0usize;
        while !s2.load(Ordering::Relaxed) {
            let word = WORDS[(i / 20) % WORDS.len()];
            eprint!("\r\x1b[2K  {} {}{}", roast(frames[i % frames.len()]), crema(word), dim(&format!("… {who}")));
            let _ = std::io::stderr().flush();
            i += 1;
            std::thread::sleep(Duration::from_millis(90));
        }
        eprint!("\r\x1b[2K");
        let _ = std::io::stderr().flush();
    });
    let out = f();
    stop.store(true, Ordering::Relaxed);
    let _ = h.join();
    out
}

/// Same as `brew`, but the spinner lives in the tile status line.
fn brew_tiled<T>(who: &str, f: impl FnOnce() -> T) -> T {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let who = who.to_string();
    let h = std::thread::spawn(move || {
        let frames = ["◜", "◠", "◝", "◞", "◡", "◟"];
        let mut i = 0usize;
        while !s2.load(Ordering::Relaxed) {
            crate::tiles::status(&format!("{} {}… {who}", frames[i % frames.len()], WORDS[(i / 20) % WORDS.len()]));
            i += 1;
            std::thread::sleep(Duration::from_millis(120));
        }
        crate::tiles::status("");
    });
    let out = f();
    stop.store(true, Ordering::Relaxed);
    let _ = h.join();
    out
}

/// y/N prompt on the terminal. Non-interactive → false.
pub fn confirm(q: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{} {q} {} ", roast("?"), dim("[y/N]"));
    let _ = std::io::stderr().flush();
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
    // ~2s max regardless of length
    let n = text.chars().filter(|c| !c.is_whitespace()).count().max(1);
    let per = Duration::from_micros((2_000_000 / n as u64).clamp(200, 8_000));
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

/// Steam curling up off the cup, then settles. Lines are drawn in place.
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
    let steam_rows = 2;
    for f in 0..frames.len() {
        if f > 0 {
            let _ = write!(e, "\x1b[{}A", lines.len() + steam_rows);
        }
        let a = frames[f];
        let b = frames[f.saturating_sub(1)];
        let _ = writeln!(e, "\x1b[2K   {}", dim(a));
        let _ = writeln!(e, "\x1b[2K   {}", dim(b));
        for l in lines {
            let _ = writeln!(e, "\x1b[2K{l}");
        }
        let _ = e.flush();
        std::thread::sleep(Duration::from_millis(110));
    }
}

/// Your message, echoed into the chat as a highlighted row.
pub fn user_msg(text: &str) {
    let w = crate::tiles::cols().unwrap_or(80);
    eprintln!();
    for (i, l) in text.lines().enumerate() {
        let lead = if i == 0 { "›" } else { " " };
        let body: String = format!(" {lead} {l}");
        let n: usize = body.chars().map(crate::tiles::cells).sum();
        let pad = " ".repeat(w.saturating_sub(n + 1));
        eprintln!("{}", paint("48;5;236;38;5;223", &format!("{body}{pad}")));
    }
}

/// The reply: a small header, then light markdown, poured out.
pub fn answer(text: &str) {
    eprintln!("\n{} {}", roast("☕"), bold(&crema("espresso")));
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
    }
}
