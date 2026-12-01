//! The screen layout. The chat scrolls on top; the chat bar (rule · input · status) is pinned
//! to the bottom. `/logging` slides a row of panes (terminal · jev · logs) in above the bar.
//! Pure ANSI scroll regions, no TUI crate. Plain output when stderr isn't a TTY or the window is tiny.
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const PANES: u16 = 10; // pane rows incl. borders
const BAR: u16 = 3; // rule, input, status

struct State {
    rows: u16,
    cols: u16,
    /// strip height currently applied to the terminal
    h: u16,
    term_title: String,
    term: Vec<String>,
    jev: Vec<String>,
    logs: Vec<String>,
    status: String,
    hint: String,
}

static ON: AtomicBool = AtomicBool::new(false);
static PANES_ON: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

/// While a request runs, the input row shows a quiet "working" hint.
pub fn busy(b: bool) {
    BUSY.store(b, Ordering::Relaxed);
    if on() {
        draw();
    }
}
static ST: Mutex<State> = Mutex::new(State {
    rows: 0,
    cols: 0,
    h: 0,
    term_title: String::new(),
    term: Vec::new(),
    jev: Vec::new(),
    logs: Vec::new(),
    status: String::new(),
    hint: String::new(),
});

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

fn want_h() -> u16 {
    if PANES_ON.load(Ordering::Relaxed) { BAR + PANES } else { BAR }
}

fn size() -> Option<(u16, u16)> {
    let tty = std::fs::File::open("/dev/tty").ok()?;
    let o = std::process::Command::new("stty").arg("size").stdin(tty).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    let mut it = s.split_whitespace().filter_map(|x| x.parse().ok());
    Some((it.next()?, it.next()?))
}

pub fn cols() -> Option<usize> {
    if on() {
        return Some(ST.lock().unwrap().cols as usize);
    }
    size().map(|(_, c)| c as usize)
}

/// Bring the layout up, or re-fit it after a resize / pane toggle. Call before each prompt.
pub fn enable() {
    if std::env::var_os("ESPRESSO_NO_TILES").is_some() || !std::io::stderr().is_terminal() {
        return;
    }
    let Some((rows, cols)) = size() else { return };
    if rows < 12 || cols < 50 || (PANES_ON.load(Ordering::Relaxed) && rows < 26) {
        PANES_ON.store(false, Ordering::Relaxed);
        if rows < 12 || cols < 50 {
            disable();
            return;
        }
    }
    let new_h = want_h();
    let mut st = ST.lock().unwrap();
    let mut out = String::new();
    let old_h = if on() && st.rows == rows { st.h } else { 0 };
    if old_h == 0 && on() {
        out.push_str("\x1b[r\x1b[2J\x1b[H"); // resized: start clean
    }
    if new_h > old_h {
        // scroll the chat up to make room for the taller strip
        out.push_str(&format!("\x1b[{};1H{}", rows - old_h.max(0), "\n".repeat((new_h - old_h) as usize)));
    } else if new_h < old_h {
        for r in (rows - old_h + 1)..=(rows - new_h) {
            out.push_str(&format!("\x1b[{r};1H\x1b[2K"));
        }
    }
    out.push_str(&format!("\x1b[1;{}r\x1b[{};1H", rows - new_h, rows - new_h));
    st.rows = rows;
    st.cols = cols;
    st.h = new_h;
    drop(st);
    let mut e = std::io::stderr().lock();
    let _ = e.write_all(out.as_bytes());
    let _ = e.flush();
    drop(e);
    ON.store(true, Ordering::Relaxed);
    draw();
}

pub fn disable() {
    if !ON.swap(false, Ordering::Relaxed) {
        return;
    }
    let st = ST.lock().unwrap();
    let mut e = std::io::stderr().lock();
    let _ = write!(e, "\x1b[r\x1b[{};1H\x1b[J", st.rows - st.h + 1);
    let _ = e.flush();
}

/// /logging — slide the panes in or out. Returns whether they're now showing.
pub fn toggle_panes() -> bool {
    let v = !PANES_ON.fetch_xor(true, Ordering::Relaxed);
    if on() {
        enable();
    }
    v && on() && PANES_ON.load(Ordering::Relaxed)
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
    let st = ST.lock().unwrap();
    let mut e = std::io::stderr().lock();
    let _ = write!(e, "\x1b[{};1H\x1b[2K\x1b[{};1H", st.rows - 1, st.rows - st.h);
    let _ = e.flush();
    drop(e);
    drop(st);
    draw();
}

/// /clear — empty the chat area and the panes.
pub fn clear() {
    {
        let mut st = ST.lock().unwrap();
        st.term.clear();
        st.term_title.clear();
        st.jev.clear();
        st.logs.clear();
    }
    let mut e = std::io::stderr().lock();
    if on() {
        let top = {
            let st = ST.lock().unwrap();
            st.rows - st.h
        };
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

/// Everything worth knowing: the logs pane and ~/.espresso/espresso.log.
pub fn log(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::config::home().join("espresso.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{t} {}", line.replace('\n', " "));
    }
    push(&mut ST.lock().unwrap().logs, line);
    panes_draw();
}

/// Strip ANSI escapes / control chars.
pub fn strip(s: &str) -> String {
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
    buf.push(strip(line));
    if buf.len() > 200 {
        buf.drain(..100);
    }
}

fn panes_draw() {
    if on() && PANES_ON.load(Ordering::Relaxed) {
        draw();
    }
}

pub fn term_start(cmd: &str) {
    let mut st = ST.lock().unwrap();
    st.term_title = strip(cmd);
    st.term.clear();
    drop(st);
    panes_draw();
}
pub fn term_line(line: &str) {
    push(&mut ST.lock().unwrap().term, line);
    panes_draw();
}
pub fn jev(line: &str) {
    push(&mut ST.lock().unwrap().jev, line);
    panes_draw();
}
/// The status row under the input: hints when idle, the spinner while working (may contain color).
pub fn status(s: &str) {
    ST.lock().unwrap().status = s.to_string();
    if on() {
        draw();
    }
}
pub fn hint(s: &str) {
    ST.lock().unwrap().hint = s.to_string();
    if on() {
        draw();
    }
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
    let (rows, cols, h) = (st.rows as usize, st.cols as usize, st.h as usize);
    let top = rows - h + 1; // first row of the strip
    let c = |code: &str, s: &str| format!("\x1b[{code}m{s}\x1b[0m");
    let mut out = String::from("\x1b7\x1b[?7l"); // save cursor, no autowrap
    if h > BAR as usize {
        let term_name = format!("terminal {}", st.term_title);
        let panes: [(&str, &[String]); 3] = [(&term_name, &st.term), ("jev", &st.jev), ("logs", &st.logs)];
        let w0 = cols * 2 / 5;
        let rest = (cols - w0) / 2;
        let widths = [cols - rest * 2, rest, rest];
        let inner = PANES as usize - 2;
        for row in 0..PANES as usize {
            out.push_str(&format!("\x1b[{};1H", top + row));
            for (i, (name, lines)) in panes.iter().enumerate() {
                let iw = widths[i] - 2;
                out.push_str(&if row == 0 {
                    let raw = format!("─ {} ", name.trim());
                    let w: usize = raw.chars().map(cells).sum();
                    let label = if w <= iw { format!("{raw}{}", "─".repeat(iw - w)) } else { fit(&raw, iw) };
                    c("38;5;94", &format!("╭{label}╮"))
                } else if row == PANES as usize - 1 {
                    c("38;5;94", &format!("╰{}╯", "─".repeat(iw)))
                } else {
                    let start = lines.len().saturating_sub(inner);
                    let txt = lines.get(start + row - 1).map(|s| s.as_str()).unwrap_or("");
                    format!("{}{}{}", c("38;5;94", "│"), c("2", &fit(txt, iw)), c("38;5;94", "│"))
                });
            }
        }
    }
    // the chat bar: a hairline rule, the input row (owned by the line editor), the status row
    out.push_str(&format!("\x1b[{};1H\x1b[2K{}", rows - 2, c("38;5;58", &"─".repeat(cols))));
    if BUSY.load(Ordering::Relaxed) {
        out.push_str(&format!("\x1b[{};1H\x1b[2K{} {}", rows - 1, c("38;5;94", "☕ ›"), c("2", "working on it · ctrl-c stops")));
    }
    if st.status.is_empty() {
        out.push_str(&format!("\x1b[{rows};1H\x1b[2K {}", c("2", &fit(&st.hint, cols - 2))));
    } else {
        out.push_str(&format!("\x1b[{rows};1H\x1b[2K{}", st.status));
    }
    out.push_str("\x1b[?7h\x1b8"); // autowrap back on, restore cursor
    drop(st);
    let mut e = std::io::stderr().lock();
    let _ = e.write_all(out.as_bytes());
    let _ = e.flush();
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_and_fits() {
        assert_eq!(super::strip("\x1b[31mred\x1b[0m\tx"), "red  x");
        assert_eq!(super::fit("abc", 5), "abc  ");
        assert_eq!(super::fit("hi ☕ there", 5), "hi ☕");
        assert_eq!(super::fit("✓ ok", 4), "✓ ok"); // ✓ is narrow
    }
}
