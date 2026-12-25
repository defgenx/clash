//! The scrollback above a session's screen, for a terminal that only gets
//! screen snapshots (the phone page): the session's output history replayed
//! at its current size, as a terminal opened now would show it.
//! `docs/remote.md` → *Its screen, live*.

/// Rows of scrollback kept at most: the desktop terminal's default.
pub const SCROLLBACK_ROWS: usize = 10_000;

/// The newest rows above the screen, drawn by `ansi`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scrollback {
    /// Each row as bytes that draw it, rows separated by CR LF, attributes
    /// reset around each: written onto a blank terminal of `rows` rows.
    pub ansi: Vec<u8>,
    /// Rows in `ansi`.
    pub rows: usize,
    /// Rows above the screen in all (at most `SCROLLBACK_ROWS`).
    pub total: usize,
}

/// The newest `want` rows that `history` scrolled off a `rows` × `cols`
/// screen. Older rows come with a larger `want`, never as a separate page,
/// so every answer is one replay and cannot be stitched wrong.
pub fn scrollback(history: &[u8], rows: u16, cols: u16, want: usize) -> Scrollback {
    let rows = rows.max(1);
    let height = usize::from(rows);
    // vt100 shows at most a screenful of scrollback at a time, so the rows
    // are taken as they scroll off, piece by piece, into `kept`; its own
    // scrollback only needs room for one piece's rows.
    let mut parser = vt100::Parser::new(rows, cols.max(1), height + 2);
    let mut kept: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    for piece in pieces(history, height) {
        let had = scrollback_len(&mut parser);
        // A view scrolled back moves up with every row pushed under it, so
        // its offset counts them once there is a row to start from.
        parser.set_scrollback(1);
        parser.process(piece);
        let new = if had == 0 {
            scrollback_len(&mut parser)
        } else {
            parser.screen().scrollback().saturating_sub(1)
        };
        let new = new.min(height);
        if new > 0 {
            parser.set_scrollback(new);
            for row in parser.screen().rows_formatted(0, u16::MAX).take(new) {
                kept.push_back(row);
            }
            while kept.len() > SCROLLBACK_ROWS {
                kept.pop_front();
            }
        }
    }
    let total = kept.len();
    let want = want.min(total);
    let mut ansi = Vec::new();
    for (i, row) in kept.iter().skip(total - want).enumerate() {
        if i > 0 {
            ansi.extend_from_slice(b"\r\n");
        }
        // Each row is drawn from the attributes it starts with.
        ansi.extend_from_slice(b"\x1b[m");
        // Written with a width past the grid's, so no row leans on autowrap.
        ansi.extend_from_slice(row);
    }
    if !ansi.is_empty() {
        ansi.extend_from_slice(b"\x1b[m");
    }
    Scrollback {
        ansi,
        rows: want,
        total,
    }
}

/// The text of the `rows` rows that `ansi` draws, one entry per row.
pub fn text(ansi: &[u8], rows: usize, cols: u16) -> Vec<String> {
    let height = u16::try_from(rows).unwrap_or(u16::MAX);
    if height == 0 {
        return Vec::new();
    }
    let mut parser = vt100::Parser::new(height, cols.max(1), 0);
    parser.process(ansi);
    parser.screen().rows(0, u16::MAX).collect()
}

/// Rows in the parser's scrollback (the view goes back to the screen).
fn scrollback_len(parser: &mut vt100::Parser) -> usize {
    parser.set_scrollback(usize::MAX);
    let len = parser.screen().scrollback();
    parser.set_scrollback(0);
    len
}

/// `bytes` cut so that no piece scrolls more than `max` rows: at most `max`
/// bytes each (a byte scrolls one row at most), and every scroll-up
/// sequence (`ESC [ n S`, up to a screenful at once) a piece of its own.
fn pieces(bytes: &[u8], max: usize) -> Vec<&[u8]> {
    let max = max.max(1);
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
            let mut end = i + 2;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b';') {
                end += 1;
            }
            if bytes.get(end) == Some(&b'S') {
                out.extend(bytes[start..i].chunks(max));
                out.push(&bytes[i..=end]);
                start = end + 1;
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out.extend(bytes[start..].chunks(max));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows `sb` draws, without their trailing spaces.
    fn text(sb: &Scrollback, cols: u16) -> Vec<String> {
        super::text(&sb.ansi, sb.rows, cols)
            .iter()
            .map(|l| l.trim_end().to_string())
            .collect()
    }

    fn numbered(n: usize) -> Vec<u8> {
        (1..=n)
            .map(|i| format!("line {i}\r\n"))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn every_row_above_the_screen_comes_back_in_order() {
        // 100 lines on a 10-row screen: 91 rows scrolled off (the cursor
        // waits on the blank 11th).
        let sb = scrollback(&numbered(100), 10, 40, usize::MAX);
        assert_eq!((sb.rows, sb.total), (91, 91));
        let rows = text(&sb, 40);
        assert_eq!(rows.len(), 91);
        assert_eq!(rows[0], "line 1");
        assert_eq!(rows[90], "line 91");
    }

    #[test]
    fn a_smaller_want_is_the_newest_rows() {
        let sb = scrollback(&numbered(100), 10, 40, 5);
        assert_eq!((sb.rows, sb.total), (5, 91));
        assert_eq!(
            text(&sb, 40),
            ["line 87", "line 88", "line 89", "line 90", "line 91"]
        );
    }

    #[test]
    fn a_screen_that_never_scrolled_has_no_scrollback() {
        let sb = scrollback(b"one\r\ntwo", 10, 40, 500);
        assert_eq!(sb, Scrollback::default());
    }

    #[test]
    fn colours_survive_and_do_not_bleed_into_the_next_row() {
        let mut out = b"\x1b[31mred\x1b[m\r\n".to_vec();
        out.extend_from_slice(b"plain\r\n");
        out.extend(numbered(10));
        let sb = scrollback(&out, 4, 20, usize::MAX);
        let mut p = vt100::Parser::new(sb.rows as u16, 20, 0);
        p.process(&sb.ansi);
        let red = p.screen().cell(0, 0).unwrap();
        assert_eq!(red.fgcolor(), vt100::Color::Idx(1));
        // Each row is drawn from the attributes it starts with, so without a
        // reset between them the red would carry on into this one.
        assert_eq!(
            p.screen().cell(1, 0).unwrap().fgcolor(),
            vt100::Color::Default
        );
    }

    #[test]
    fn a_full_width_row_does_not_swallow_the_next() {
        let wide = format!("{}\r\nnext\r\n", "x".repeat(20));
        let mut out = wide.into_bytes();
        out.extend(numbered(5));
        let sb = scrollback(&out, 3, 20, usize::MAX);
        let rows = text(&sb, 20);
        assert_eq!(rows[0], "x".repeat(20));
        assert_eq!(rows[1], "next");
    }

    #[test]
    fn rows_pushed_by_a_scroll_up_sequence_are_kept() {
        // Three lines, then a whole screen scrolled away at once.
        let sb = scrollback(b"a\r\nb\r\nc\x1b[9S", 3, 10, usize::MAX);
        assert_eq!(text(&sb, 10), ["a", "b", "c"]);
    }

    #[test]
    fn pieces_keep_every_byte_and_isolate_scroll_ups() {
        let bytes = b"0123456789\x1b[5Sabc\x1b[2Jxyz";
        let cut = pieces(bytes, 4);
        assert_eq!(cut.concat(), bytes.to_vec());
        assert!(cut.contains(&&b"\x1b[5S"[..]));
        assert!(cut.iter().all(|p| p.len() <= 4 || p.ends_with(b"S")));
    }

    #[test]
    fn scrollback_is_bounded() {
        let sb = scrollback(&numbered(SCROLLBACK_ROWS + 500), 10, 30, usize::MAX);
        assert_eq!(sb.total, SCROLLBACK_ROWS);
        assert_eq!(
            text(&sb, 30).last().unwrap(),
            &format!("line {}", SCROLLBACK_ROWS + 491)
        );
    }
}
