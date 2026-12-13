//! **Words**: text people type for others to read (chat, a name), as every part of a game keeps
//! it: the rules ([`Event::Say`](crate::Event)), a server passing words on without them, a client
//! before it sends. One rule, so what a client shows as said is what everyone else is shown.

/// `text` as it is kept: on one line (control characters, line breaks and tabs become spaces,
/// and runs of spaces one), without the invisible characters that reorder text (bidi
/// embeddings, overrides and isolates: they would make a line read as something else), trimmed,
/// and cut to `max_bytes` of UTF-8 at a character boundary.
pub fn clean(text: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_bytes));
    let mut space = false;
    for c in text.chars() {
        if matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            if out.len() + 1 + c.len_utf8() > max_bytes {
                break;
            }
            out.push(' ');
            space = false;
        }
        if out.len() + c.len_utf8() > max_bytes {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn words_are_kept_on_one_line_trimmed() {
        assert_eq!(clean("  hello\tthere \n\n friend  ", 64), "hello there friend");
        assert_eq!(clean("\u{7}\u{0}", 64), "");
    }

    #[test]
    fn nothing_reorders_what_is_read() {
        assert_eq!(clean("abc\u{202E}fed\u{2066}x\u{2069}", 64), "abcfedx");
    }

    #[test]
    fn words_are_cut_at_a_character_boundary() {
        assert_eq!(clean("añb", 2), "a");
        assert_eq!(clean("ab cd", 3), "ab");
        assert_eq!(clean("ab cd", 4), "ab c");
    }
}
