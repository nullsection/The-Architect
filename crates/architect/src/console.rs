//! Mirrors a console that belongs to another window.
//!
//! A process can be attached to only one console, so each mirrored session
//! gets its own helper: `architect.exe --mirror <pid>`. The helper reads the
//! screen buffer and writes frames to stdout; bytes on its stdin become keys.
//! It never resizes, clears or closes the other console.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, GetConsoleCursorInfo, GetConsoleScreenBufferInfo,
    ReadConsoleOutputW, SetConsoleCtrlHandler, WriteConsoleInputW, CHAR_INFO, CONSOLE_CURSOR_INFO,
    CONSOLE_SCREEN_BUFFER_INFO, COORD, INPUT_RECORD, KEY_EVENT, SMALL_RECT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};

use crate::transcript;

pub const ARGUMENT: &str = "--mirror";
const POLL: Duration = Duration::from_millis(33);
const HISTORY: i16 = 1000;
/// Matching rows that show the text has moved, rather than changed.
const MATCH: usize = 3;

/// One update: the console's size, then terminal output that draws it.
pub fn read_frame(from: &mut impl Read) -> io::Result<(u16, u16, Vec<u8>)> {
    let mut head = [0u8; 8];
    from.read_exact(&mut head)?;
    let short = |i: usize| u16::from_le_bytes([head[i], head[i + 1]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let mut body = vec![0; len as usize];
    from.read_exact(&mut body)?;
    Ok((short(0), short(2), body))
}
fn write_frame(to: &mut impl Write, cols: i16, rows: i16, body: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(8 + body.len());
    frame.extend((cols as u16).to_le_bytes());
    frame.extend((rows as u16).to_le_bytes());
    frame.extend((body.len() as u32).to_le_bytes());
    frame.extend(body);
    to.write_all(&frame)?;
    to.flush()
}

/// The helper's whole life. Errors go to stderr, which the app shows.
pub fn mirror(pid: u32) -> i32 {
    match unsafe { run(pid) } {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

unsafe fn run(pid: u32) -> Result<(), String> {
    // Attaching can replace the standard handles, so keep private copies.
    let mut out = duplicate(io::stdout().as_raw_handle())?;
    let keys = duplicate(io::stdin().as_raw_handle())?;
    let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
    if process.is_null() {
        return Err(format!(
            "Cannot open this session: {}",
            io::Error::last_os_error()
        ));
    }
    FreeConsole();
    if AttachConsole(pid) == 0 {
        return Err(format!(
            "Cannot connect to this session's window: {}",
            io::Error::last_os_error()
        ));
    }
    // Ctrl+C in that window is meant for Claude, not for this helper.
    SetConsoleCtrlHandler(None, 1);
    let screen = open("CONOUT$")?;
    let input = open("CONIN$")? as usize;
    std::thread::spawn(move || {
        type_keys(keys, input as HANDLE);
        std::process::exit(0); // The Architect closed its end, or is gone
    });

    let mut view = View {
        pid,
        ..Default::default()
    };
    loop {
        let frame = view.update(screen)?;
        if let Some((cols, rows, body)) = frame {
            if write_frame(&mut out, cols, rows, &body).is_err() {
                return Ok(());
            }
        }
        if WaitForSingleObject(process, POLL.as_millis() as u32) != WAIT_TIMEOUT {
            return Ok(()); // Claude exited
        }
    }
}

unsafe fn duplicate(handle: HANDLE) -> Result<File, String> {
    let (me, mut copy) = (GetCurrentProcess(), std::ptr::null_mut());
    if DuplicateHandle(me, handle, me, &mut copy, 0, 0, DUPLICATE_SAME_ACCESS) == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(File::from_raw_handle(copy))
}

unsafe fn open(name: &str) -> Result<HANDLE, String> {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let handle = CreateFileW(
        wide.as_ptr(),
        FILE_GENERIC_READ | FILE_GENERIC_WRITE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        std::ptr::null(),
        OPEN_EXISTING,
        0,
        std::ptr::null_mut(),
    );
    if handle == INVALID_HANDLE_VALUE {
        return Err(format!("{name}: {}", io::Error::last_os_error()));
    }
    Ok(handle)
}

fn type_keys(mut keys: File, input: HANDLE) {
    let (mut buf, mut pending) = ([0u8; 4096], Vec::new());
    while let Ok(n @ 1..) = keys.read(&mut buf) {
        pending.extend(&buf[..n]);
        for unit in take_text(&mut pending)
            .encode_utf16()
            .collect::<Vec<_>>()
            .chunks(512)
        {
            let records: Vec<INPUT_RECORD> = unit.iter().map(|&c| key(c)).collect();
            let mut done = 0;
            unsafe { WriteConsoleInputW(input, records.as_ptr(), records.len() as u32, &mut done) };
        }
    }
}

/// Removes the complete characters, leaving a split one for the next read.
fn take_text(pending: &mut Vec<u8>) -> String {
    let whole = match std::str::from_utf8(pending) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => pending.len(),
    };
    let rest = pending.split_off(whole);
    String::from_utf8_lossy(&std::mem::replace(pending, rest)).into_owned()
}

/// A key press that carries only a character, as Claude reads a character stream.
fn key(unit: u16) -> INPUT_RECORD {
    let mut record: INPUT_RECORD = unsafe { std::mem::zeroed() };
    record.EventType = KEY_EVENT as u16;
    record.Event.KeyEvent.bKeyDown = 1;
    record.Event.KeyEvent.wRepeatCount = 1;
    record.Event.KeyEvent.uChar.UnicodeChar = unit;
    record
}

type Row = Vec<(u16, u16)>; // character, attributes

#[derive(Default)]
struct View {
    pid: u32,
    cols: i16,
    rows: i16,
    /// First buffer row shown. Follows output, not scrolling in the other window.
    top: i16,
    screen: Vec<Row>,
    cursor: (i16, i16, bool),
}

impl View {
    unsafe fn update(&mut self, h: HANDLE) -> Result<Option<(i16, i16, Vec<u8>)>, String> {
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        if GetConsoleScreenBufferInfo(h, &mut info) == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        let mut shape = CONSOLE_CURSOR_INFO {
            dwSize: 0,
            bVisible: 0,
        };
        GetConsoleCursorInfo(h, &mut shape);
        let w = info.srWindow;
        let (cols, rows) = (w.Right - w.Left + 1, w.Bottom - w.Top + 1);

        let mut out = String::new();
        let at = info.dwCursorPosition;
        let first = self.screen.is_empty();
        let restart = first || (cols, rows) != (self.cols, self.rows) || at.Y < self.top;
        // The other window may be scrolled down past the cursor.
        let follow = if w.Top > at.Y {
            (at.Y - rows + 1).max(0)
        } else {
            w.Top
        };
        let top = if restart {
            follow
        } else {
            follow.max(self.top)
        };
        if restart {
            out.push_str("\x1b[?7l\x1b[0m\x1b[H\x1b[2J\x1b[3J");
            let start = (top - HISTORY).max(0);
            for row in read(h, w.Left, cols, start, top - start)? {
                draw(&row, &mut out);
                out.push_str("\r\n");
            }
            if top == start {
                // This console keeps no history, but Claude does.
                let shown: Vec<String> =
                    read(h, w.Left, cols, top, rows)?.iter().map(text).collect();
                for line in transcript::before(self.pid, cols as usize, &shown) {
                    out.push_str(&line);
                    out.push_str("\r\n");
                }
            }
            out.push_str(&"\r\n".repeat(rows as usize - 1));
        } else if top > self.top {
            let start = self.top.max(top - HISTORY);
            scroll(&read(h, w.Left, cols, start, top - start)?, rows, &mut out);
        }

        let screen = read(h, w.Left, cols, top, rows)?;
        let cursor = (at.X - w.Left, at.Y - top, shape.bVisible != 0);
        if !restart && top == self.top && screen == self.screen && cursor == self.cursor {
            return Ok(None);
        }
        let mut redraw = restart || top != self.top;
        if !redraw {
            let gone = moved_up(&self.screen, &screen);
            if gone > 0 {
                scroll(&self.screen[..gone], rows, &mut out);
                redraw = true;
            }
        }
        for (y, row) in screen.iter().enumerate() {
            if redraw || self.screen.get(y) != Some(row) {
                out.push_str(&format!("\x1b[{};1H", y + 1));
                draw(row, &mut out);
            }
        }
        let (x, y, visible) = cursor;
        let on_screen = visible && (0..rows).contains(&y);
        out.push_str(&format!("\x1b[0m\x1b[{};{}H", y.max(0) + 1, x.max(0) + 1));
        out.push_str(if on_screen { "\x1b[?25h" } else { "\x1b[?25l" });
        *self = View {
            pid: self.pid,
            cols,
            rows,
            top,
            screen,
            cursor,
        };
        Ok(Some((cols, rows, out.into_bytes())))
    }
}

/// How many rows have left the top, in a console whose window never moves.
/// The prompt at the bottom stays in place, so only the rows above it count.
fn moved_up(old: &[Row], new: &[Row]) -> usize {
    let filled = |row: &Row| row.iter().any(|c| !matches!(c.0, 0 | 0x20));
    let same = |gone: usize| {
        let pairs = old[gone..].iter().zip(new);
        let same = pairs.take_while(|(a, b)| a == b);
        same.filter(|(a, _)| filled(a)).count()
    };
    let still = same(0);
    if still >= MATCH || !old.iter().any(filled) {
        return 0; // the top did not move
    }
    (1..old.len())
        .find(|&gone| same(gone) >= MATCH.max(still + 1))
        .unwrap_or(0)
}

fn text(row: &Row) -> String {
    let units: Vec<u16> = row.iter().map(|c| c.0).collect();
    String::from_utf16_lossy(&units)
}

/// Moves rows that have left the screen into the terminal's history, as they
/// were last drawn. More may have passed than fit on one screen.
fn scroll(passed: &[Row], rows: i16, out: &mut String) {
    let (shown, rest) = passed.split_at(passed.len().min(rows as usize));
    for (y, row) in shown.iter().enumerate() {
        out.push_str(&format!("\x1b[{};1H", y + 1));
        draw(row, out);
    }
    out.push_str(&format!("\x1b[0m\x1b[{rows};1H"));
    for row in rest {
        out.push_str("\r\n");
        draw(row, out);
    }
    out.push_str(&"\r\n".repeat(shown.len()));
}

unsafe fn read(h: HANDLE, left: i16, cols: i16, top: i16, rows: i16) -> Result<Vec<Row>, String> {
    let mut out = Vec::with_capacity(rows.max(0) as usize);
    let mut y = top;
    while y < top + rows {
        let count = (top + rows - y).min(50); // large reads can fail
        let mut cells: Vec<CHAR_INFO> = vec![std::mem::zeroed(); cols as usize * count as usize];
        let mut area = SMALL_RECT {
            Left: left,
            Top: y,
            Right: left + cols - 1,
            Bottom: y + count - 1,
        };
        let (size, origin) = (COORD { X: cols, Y: count }, COORD { X: 0, Y: 0 });
        if ReadConsoleOutputW(h, cells.as_mut_ptr(), size, origin, &mut area) == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        out.extend(cells.chunks(cols as usize).map(|row| {
            row.iter()
                .map(|c| (c.Char.UnicodeChar, c.Attributes))
                .collect::<Row>()
        }));
        y += count;
    }
    Ok(out)
}

const TRAILING_HALF: u16 = 0x200;
const REVERSE: u16 = 0x4000;
const UNDERLINE: u16 = 0x8000;

/// Draws one row and clears the rest of its line.
fn draw(row: &Row, out: &mut String) {
    let blank = |c: &(u16, u16)| matches!(c.0, 0 | 0x20) && c.1 & 0xc0f0 == 0;
    let used = row.iter().rposition(|c| !blank(c)).map_or(0, |i| i + 1);
    for run in row[..used].chunk_by(|a, b| style(a.1) == style(b.1)) {
        out.push_str(&sgr(run[0].1));
        let units: Vec<u16> = run
            .iter()
            .filter(|c| c.1 & TRAILING_HALF == 0)
            .map(|c| if c.0 < 0x20 { 0x20 } else { c.0 })
            .collect();
        out.push_str(&String::from_utf16_lossy(&units));
    }
    out.push_str("\x1b[0m\x1b[K");
}
fn style(attributes: u16) -> u16 {
    attributes & (0xff | REVERSE | UNDERLINE)
}
fn sgr(attributes: u16) -> String {
    // The console stores blue in bit 0 and red in bit 2; terminals swap them.
    let ansi = |c: u16| (c & 0b1010) | (c & 1) << 2 | (c & 4) >> 2;
    let code = |c: u16, base: u16| {
        if c & 8 != 0 {
            base + 60 + (c & 7)
        } else {
            base + c
        }
    };
    let (fg, bg) = (attributes & 15, attributes >> 4 & 15);
    let mut s = String::from("\x1b[0");
    if fg != 7 {
        s.push_str(&format!(";{}", code(ansi(fg), 30)));
    }
    if bg != 0 {
        s.push_str(&format!(";{}", code(ansi(bg), 40)));
    }
    if attributes & REVERSE != 0 {
        s.push_str(";7");
    }
    if attributes & UNDERLINE != 0 {
        s.push_str(";4");
    }
    s.push('m');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(sgr(0x07), "\x1b[0m");
        assert_eq!(sgr(0x0c), "\x1b[0;91m"); // bright red
        assert_eq!(sgr(0x19), "\x1b[0;94;44m"); // bright blue on blue
    }
    #[test]
    fn rows_drop_padding_and_wide_halves() {
        let mut out = String::new();
        let row = vec![
            (0x4f60, 0x107),
            (0x4f60, 0x207),
            (b'a' as u16, 7),
            (0x20, 7),
            (0x20, 7),
        ];
        draw(&row, &mut out);
        assert_eq!(out, "\x1b[0m你a\x1b[0m\x1b[K");
    }
    #[test]
    fn fast_output_reaches_the_history() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line, Point};
        use alacritty_terminal::term::{Config, Term};
        use alacritty_terminal::vte::ansi::Processor;
        let size = crate::session::Size { cols: 20, rows: 5 };
        for count in [2, 5, 12] {
            let mut term = Term::new(Config::default(), &size, VoidListener);
            let mut out = String::from("old prompt box");
            let passed: Vec<Row> = (0..count)
                .map(|n| format!("row{n}").encode_utf16().map(|c| (c, 7)).collect())
                .collect();
            scroll(&passed, 5, &mut out);
            Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
                .advance(&mut term, out.as_bytes());
            assert_eq!(term.history_size(), count);
            let text = term.bounds_to_string(
                Point::new(Line(-(count as i32)), Column(0)),
                Point::new(Line(-1), Column(19)),
            );
            let expected: Vec<String> = (0..count).map(|n| format!("row{n}")).collect();
            assert_eq!(text.trim().lines().collect::<Vec<_>>(), expected);
        }
    }
    #[test]
    fn notices_text_moving_up() {
        let rows = |text: &str| -> Vec<Row> {
            let row = |l: &str| l.encode_utf16().map(|c| (c, 7)).collect();
            text.split('/').map(row).collect()
        };
        let old = rows("a/b/c/d/e/f/----/> /----");
        assert_eq!(moved_up(&old, &rows("c/d/e/f/g/h/----/> /----")), 2);
        assert_eq!(moved_up(&old, &rows("a/b/c/d/e/f/----/> hi/----")), 0);
        assert_eq!(moved_up(&old, &rows("v/w/x/y/z/q/----/> /----")), 0);
        assert_eq!(moved_up(&rows("///"), &rows("a/b/c/")), 0);
    }
    #[test]
    fn split_characters_wait() {
        let mut p = vec![b'a', 0xe2, 0x9c];
        assert_eq!(take_text(&mut p), "a");
        p.push(0x93);
        assert_eq!(take_text(&mut p), "✓");
        assert!(p.is_empty());
    }
    #[test]
    fn frames_round_trip() {
        let mut b = Vec::new();
        write_frame(&mut b, 120, 30, b"hi").unwrap();
        assert_eq!(
            read_frame(&mut b.as_slice()).unwrap(),
            (120, 30, b"hi".to_vec())
        );
    }
}
