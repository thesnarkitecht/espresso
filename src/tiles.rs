//! Built-in tiling: the chat scrolls on top; below it a strip of live panes
//! (terminal · [logs] · jev · shots) and the chat bar (rule · input · hints/status). Pure ANSI scroll regions, no TUI crate.
//! Falls back to plain output when stderr isn't a TTY or the window is too small.
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const PANES: usize = 9; // pane rows incl. borders
const H: u16 = PANES as u16 + 3; // + chat bar: rule, input, hint

struct State {
    rows: u16,
    cols: u16,
    term_title: String,
    term: Vec<String>,
    jev: Vec<String>,
    shots: Vec<(char, String)>,
    logs: Vec<String>,
    status: String,
    hint: String,
}

static ON: AtomicBool = AtomicBool::new(false);
static ST: Mutex<State> = Mutex::new(State {
    rows: 0,
    cols: 0,
    term_title: String::new(),
    term: Vec::new(),
    jev: Vec::new(),
    shots: Vec::new(),
    logs: Vec::new(),
    status: String::new(),
    hint: String::new(),
});
static LOGS: AtomicBool = AtomicBool::new(false);

/// /logging — toggle the logs pane. Returns the new state.
pub fn toggle_logs() -> bool {
    let v = !LOGS.fetch_xor(true, Ordering::Relaxed);
    draw();
    v
}

/// Everything worth knowing goes here: the logs pane and ~/.espresso/espresso.log.
pub fn log(line: &str) {
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::config::home().join("espresso.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{t} {}", line.replace('\n', " "));
    }
    if on() {
        push(&mut ST.lock().unwrap().logs, line);
        draw();
    }
}

pub fn hint(s: &str) {
    ST.lock().unwrap().hint = s.to_string();
    draw();
}

pub fn cols() -> Option<usize> {
    if on() {
        return Some(ST.lock().unwrap().cols as usize);
    }
    size().map(|(_, c)| c as usize)
}

/// Park the cursor on the chat bar's input row, ready for the line editor.
pub fn input_begin() {
    if !on() {
        return;
    }
    let rows = ST.lock().unwrap().rows;
    let mut e = std::io::stderr().lock();
    let _ = write!(e, "\x1b[{};1H\x1b[2K", rows - 1);
    let _ = e.flush();
}

/// Wipe the input row and put the cursor back at the bottom of the chat.
pub fn input_end() {
    if !on() {
        return;
    }
    let rows = ST.lock().unwrap().rows;
    let mut e = std::io::stderr().lock();
    let _ = write!(e, "\x1b[{};1H\x1b[2K\x1b[{};1H", rows - 1, rows - H);
    let _ = e.flush();
    drop(e);
    draw();
}

/// /clear — empty the chat area and the panes.
pub fn clear() {
    {
        let mut st = ST.lock().unwrap();
        st.term.clear();
        st.term_title.clear();
        st.jev.clear();
        st.shots.clear();
        st.logs.clear();
    }
    let mut e = std::io::stderr().lock();
    if on() {
        let top = ST.lock().unwrap().rows - H;
        let _ = write!(e, "\x1b[1;1H");
        for r in 1..=top {
            let _ = write!(e, "\x1b[{r};1H\x1b[2K");
        }
        let _ = write!(e, "\x1b[1;1H");
    } else {
        let _ = write!(e, "\x1b[H\x1b[2J");
    }
    let _ = e.flush();
    drop(e);
    draw();
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

fn size() -> Option<(u16, u16)> {
    let tty = std::fs::File::open("/dev/tty").ok()?;
    let o = std::process::Command::new("stty").arg("size").stdin(tty).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    let mut it = s.split_whitespace().filter_map(|x| x.parse().ok());
    Some((it.next()?, it.next()?))
}

/// Enable (or re-fit after a resize). Call before each prompt.
pub fn enable() {
    if std::env::var_os("ESPRESSO_NO_TILES").is_some() || !std::io::stderr().is_terminal() {
        return;
    }
    let Some((rows, cols)) = size() else { return };
    if rows < 24 || cols < 70 {
        disable();
        return;
    }
    let top = rows - H;
    let mut e = std::io::stderr().lock();
    let first = !on();
    if first {
        // push existing content up to make room for the strip
        let _ = write!(e, "{}", "\n".repeat(H as usize));
    }
    {
        let mut st = ST.lock().unwrap();
        st.rows = rows;
        st.cols = cols;
    }
    let _ = write!(e, "\x1b[1;{top}r\x1b[{top};1H");
    let _ = e.flush();
    ON.store(true, Ordering::Relaxed);
    drop(e);
    draw();
}

pub fn disable() {
    if !ON.swap(false, Ordering::Relaxed) {
        return;
    }
    let rows = ST.lock().unwrap().rows;
    let mut e = std::io::stderr().lock();
    let _ = write!(e, "\x1b[r\x1b[{};1H\x1b[J", rows - H + 1);
    let _ = e.flush();
}

fn clean(s: &str) -> String {
    // strip ANSI escapes / control chars so panes stay aligned
    let mut out = String::new();
    let mut esc = false;
    for c in s.chars() {
        if esc {
            if c.is_ascii_alphabetic() || c == '\x07' {
                esc = false;
            }
        } else if c == '\x1b' {
            esc = true;
        } else if c == '\t' {
            out.push_str("  ");
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn push(buf: &mut Vec<String>, line: &str) {
    buf.push(clean(line));
    if buf.len() > 200 {
        buf.drain(..100);
    }
}

pub fn term_start(cmd: &str) {
    if !on() {
        return;
    }
    let mut st = ST.lock().unwrap();
    st.term_title = clean(cmd);
    st.term.clear();
    drop(st);
    draw();
}
pub fn term_line(line: &str) {
    if !on() {
        return;
    }
    push(&mut ST.lock().unwrap().term, line);
    draw();
}
pub fn jev(line: &str) {
    if !on() {
        return;
    }
    push(&mut ST.lock().unwrap().jev, line);
    draw();
}
pub fn shots(list: Vec<(char, String)>) {
    ST.lock().unwrap().shots = list;
    if on() {
        draw();
    }
}
pub fn status(s: &str) {
    if !on() {
        return;
    }
    ST.lock().unwrap().status = s.to_string();
    draw();
}

/// Terminal cell width: emoji / CJK take two. shortcut: covers the common wide blocks, not full UAX #11.
pub fn cells(c: char) -> usize {
    let u = c as u32;
    let wide = matches!(u, 0x1100..=0x115F | 0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE
        | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5
        | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C
        | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

/// Pad/cut to exactly `w` cells.
fn fit(s: &str, w: usize) -> String {
    let (mut t, mut n) = (String::new(), 0);
    for c in s.chars() {
        if n + cells(c) > w {
            break;
        }
        n += cells(c);
        t.push(c);
    }
    t.push_str(&" ".repeat(w - n));
    t
}

fn draw() {
    if !on() {
        return;
    }
    let st = ST.lock().unwrap();
    let (rows, cols) = (st.rows as usize, st.cols as usize);
    let top = rows - H as usize + 1; // first row of the strip
    let inner = PANES - 2; // content rows per pane
    let shots: Vec<String> = st.shots.iter().map(|(m, s)| format!("{m} {s}")).collect();
    let term_name = format!("terminal {}", st.term_title);
    let mut panes: Vec<(&str, &[String])> = vec![(&term_name, &st.term)];
    if LOGS.load(Ordering::Relaxed) {
        panes.push(("logs", &st.logs));
    }
    panes.push(("jev", &st.jev));
    panes.push(("shots", &shots));
    // terminal gets the lion's share; the rest split evenly
    let w0 = if panes.len() == 3 { cols / 2 } else { cols * 2 / 5 };
    let rest = (cols - w0) / (panes.len() - 1);
    let widths: Vec<usize> = (0..panes.len()).map(|i| if i == 0 { cols - rest * (panes.len() - 1) } else { rest }).collect();
    let c = |code: &str, s: &str| format!("\x1b[{code}m{s}\x1b[0m");
    let mut out = String::from("\x1b7\x1b[?7l"); // save cursor, no autowrap
    for row in 0..PANES {
        out.push_str(&format!("\x1b[{};1H", top + row));
        for (i, (name, lines)) in panes.iter().enumerate() {
            let iw = widths[i] - 2;
            let line = if row == 0 {
                let raw = format!("─ {} ", name.trim());
                let w: usize = raw.chars().map(cells).sum();
                let label = if w <= iw { format!("{raw}{}", "─".repeat(iw - w)) } else { fit(&raw, iw) };
                c("38;5;130", &format!("╭{label}╮"))
            } else if row == PANES - 1 {
                c("38;5;130", &format!("╰{}╯", "─".repeat(iw)))
            } else {
                let start = lines.len().saturating_sub(inner);
                let txt = lines.get(start + row - 1).map(|s| s.as_str()).unwrap_or("");
                format!("{}{}{}", c("38;5;130", "│"), c("2", &fit(txt, iw)), c("38;5;130", "│"))
            };
            out.push_str(&line);
        }
    }
    // chat bar: rule (input row is left to the line editor) + hint/status
    out.push_str(&format!("\x1b[{};1H\x1b[2K{}", top + PANES, c("38;5;94", &"─".repeat(cols))));
    let foot = if st.status.is_empty() { c("2", &fit(&st.hint, cols - 2)) } else { c("38;5;180", &fit(&st.status, cols - 2)) };
    out.push_str(&format!("\x1b[{};1H\x1b[2K {foot}", rows));
    out.push_str("\x1b[?7h\x1b8"); // autowrap back on, restore cursor
    let mut e = std::io::stderr().lock();
    let _ = e.write_all(out.as_bytes());
    let _ = e.flush();
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_ansi() {
        assert_eq!(super::clean("\x1b[31mred\x1b[0m\tx"), "red  x");
        assert_eq!(super::fit("abc", 5), "abc  ");
        assert_eq!(super::fit("hi ☕ there", 5), "hi ☕");
        assert_eq!(super::fit("✓ ok", 4), "✓ ok"); // ✓ is narrow
    }
}
