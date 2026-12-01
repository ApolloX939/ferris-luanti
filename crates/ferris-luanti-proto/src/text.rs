//! Text helpers for what Luanti sends as strings.

/// Removes Luanti's escape sequences from `s`, leaving the plain text
/// (`unescape_enriched` in `util/string.h`, verified).
///
/// Chat and other text can carry colors and translations as escape
/// sequences that start with the byte `0x1b`. This follows Luanti's rule
/// exactly:
///
/// - `ESC (` begins a sequence that runs to the next `)`, where a backslash
///   makes the next character part of the sequence (so `\)` does not end
///   it). Both the delimiters and everything between are dropped.
/// - `ESC` followed by any other character drops both.
/// - A trailing `ESC` is dropped.
///
/// An unterminated `ESC (` sequence swallows the rest of the string, as it
/// does in Luanti.
pub fn unescape_enriched(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => break,
            Some('(') => {
                while let Some(inner) = chars.next() {
                    match inner {
                        ')' => break,
                        // an escaped character is part of the sequence
                        '\\' => {
                            chars.next();
                        }
                        _ => {}
                    }
                }
            }
            // `ESC x` drops x too
            Some(_) => {}
        }
    }
    out
}

/// How deeply translations may sit inside each other's arguments; the text
/// beyond is kept as it is, so a hostile string cannot exhaust the stack.
const MAX_TRANSLATION_DEPTH: u8 = 32;

/// What Luanti's client makes of the translation markup in `s` when it has no
/// translation for the text (`translate_string` in `util/string.cpp`,
/// verified against 5.18.0): the markers go, and the arguments are put where
/// the text wants them. Other escapes, such as colors, stay where they are,
/// except inside a translated text itself (its arguments keep theirs).
/// Ferris Luanti does not read the server's translation files.
///
/// This is what a button's label becomes before it is sent back to the
/// server. To show text to a person, [`unescape_enriched`] removes every
/// escape.
pub fn translate_without_catalog(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    translate_all(&chars, &mut 0, 0)
}

/// Reads the escape at `chars[*i]` (an `ESC`), leaving `*i` after it, and
/// returns its kind: what comes before the first `@`.
fn escape_kind(chars: &[char], i: &mut usize) -> String {
    *i += 1;
    let (start, end) = match chars.get(*i) {
        None => (*i, *i),
        Some('(') => {
            *i += 1;
            let start = *i;
            while chars.get(*i).is_some_and(|c| *c != ')') {
                *i += if chars[*i] == '\\' { 2 } else { 1 };
            }
            let end = (*i).min(chars.len());
            *i = (*i + 1).min(chars.len());
            (start, end)
        }
        Some(_) => {
            *i += 1;
            (*i - 1, *i)
        }
    };
    chars[start..end]
        .iter()
        .take_while(|c| **c != '@')
        .collect()
}

/// Plain text, translations in it replaced, up to the end or an end marker.
fn translate_all(chars: &[char], i: &mut usize, depth: u8) -> String {
    let mut out = String::new();
    if depth >= MAX_TRANSLATION_DEPTH {
        out.extend(&chars[*i..]);
        *i = chars.len();
        return out;
    }
    while let Some(&c) = chars.get(*i) {
        if c != '\x1b' {
            out.push(c);
            *i += 1;
            continue;
        }
        let start = *i;
        match escape_kind(chars, i).as_str() {
            "E" => break,
            "T" => out.push_str(&translate_template(chars, i, depth + 1)),
            _ => out.extend(&chars[start..*i]),
        }
    }
    out
}

/// The text after a translation's start marker, up to its end.
fn translate_template(chars: &[char], i: &mut usize, depth: u8) -> String {
    // gather the template, with `@n` where each argument goes
    let mut template = String::new();
    let mut args: Vec<String> = Vec::new();
    let mut next = 1u32;
    while let Some(&c) = chars.get(*i) {
        if c != '\x1b' {
            template.push(c);
            if c == '@' {
                template.push('@');
            }
            *i += 1;
            continue;
        }
        match escape_kind(chars, i).as_str() {
            "E" => break,
            "F" => {
                if let Some(digit) = char::from_digit(next, 10) {
                    template.push('@');
                    template.push(digit);
                    next += 1;
                }
                // a tenth argument and later are read and not placed
                args.push(translate_all(chars, i, depth + 1));
            }
            _ => {}
        }
    }
    // put the arguments back
    let mut out = String::new();
    let mut rest = template.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '@' || rest.peek().is_none() {
            out.push(c);
            continue;
        }
        match rest.next() {
            Some('@') => out.push('@'),
            Some(d) => {
                let index = d.to_digit(10).and_then(|d| d.checked_sub(1));
                if let Some(arg) = index.and_then(|n| args.get(n as usize)) {
                    out.push_str(arg);
                }
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `core.translate(domain, template, args...)` sends.
    fn marked(domain: &str, parts: &str) -> String {
        format!("\x1b(T@{domain}){parts}\x1bE")
    }

    fn arg(value: &str) -> String {
        format!("\x1bF{value}\x1bE")
    }

    #[test]
    fn translation_markup_gives_way_to_the_text_and_its_arguments() {
        let tr = translate_without_catalog;
        assert_eq!(tr("plain @1 @@ text"), "plain @1 @@ text");
        assert_eq!(tr(&marked("mod", "Save")), "Save");
        assert_eq!(tr(&format!("<{}>", marked("mod", "Save"))), "<Save>");
        let two = marked("mod", &format!("{} of {}", arg("3"), arg("10")));
        assert_eq!(tr(&two), "3 of 10");
        // an at sign in the template or an argument stays one
        let at = marked("mod", &format!("me@home {}", arg("a@b @1")));
        assert_eq!(tr(&at), "me@home a@b @1");
        // an argument may itself be translated, and a plural has a number
        let nested = marked("mod", &format!("a {}", arg(&marked("mod", "b"))));
        assert_eq!(tr(&nested), "a b");
        assert_eq!(tr("\x1b(T@mod@5)apples\x1bE"), "apples");
    }

    #[test]
    fn other_escapes_stay_outside_a_translation_and_go_inside() {
        let tr = translate_without_catalog;
        let red = "\x1b(c@#f00)";
        assert_eq!(tr(&format!("{red}x")), format!("{red}x"));
        assert_eq!(tr(&marked("mod", &format!("{red}x"))), "x");
        // but an argument is outside the template
        let colored = marked("mod", &arg(&format!("{red}x")));
        assert_eq!(tr(&colored), format!("{red}x"));
        // an end with nothing open ends the text
        assert_eq!(tr("a\x1bEb"), "a");
    }

    #[test]
    fn broken_translation_markup_does_not_panic_or_recurse_forever() {
        for s in [
            "\x1b",
            "\x1b(",
            "\x1b(T@mod",
            "\x1b(T@mod)never ends",
            "\x1b(T@mod)\x1bFnever ends",
            "\x1b(T@mod)ends in an escape\x1b",
            "x\x1b(T@a\\",
        ] {
            let _ = translate_without_catalog(s);
        }
        let deep = "\x1b(T@m)\x1bF".repeat(100_000);
        let _ = translate_without_catalog(&deep);
        // more than nine arguments: the rest are left out
        let many: String = (0..12).map(|i| arg(&i.to_string())).collect();
        assert_eq!(translate_without_catalog(&marked("m", &many)), "012345678");
    }

    #[test]
    fn plain_text_is_untouched() {
        assert_eq!(unescape_enriched(""), "");
        assert_eq!(unescape_enriched("hello, wörld 😀"), "hello, wörld 😀");
    }

    #[test]
    fn color_sequences_are_removed() {
        // what core.colorize and core.get_color_escape_sequence produce
        assert_eq!(
            unescape_enriched("a \x1b(c@#ff0000)red\x1b(c@#ffffff) b"),
            "a red b"
        );
        assert_eq!(unescape_enriched("\x1b(T@mod)Hello\x1b(T@mod)"), "Hello");
    }

    #[test]
    fn a_backslash_escapes_the_closing_parenthesis() {
        assert_eq!(unescape_enriched("x\x1b(T@a\\)b)y"), "xy");
        // an escaped backslash does not escape what follows it
        assert_eq!(unescape_enriched("x\x1b(T@a\\\\)y"), "xy");
    }

    #[test]
    fn other_escapes_drop_the_next_character() {
        assert_eq!(unescape_enriched("a\x1bEb"), "ab");
        assert_eq!(unescape_enriched("a\x1b"), "a");
        // each ESC takes the character after it, even another ESC
        assert_eq!(unescape_enriched("\x1b\x1b\x1bx"), "");
        assert_eq!(unescape_enriched("\x1b\x1b\x1b\x1bx"), "x");
    }

    #[test]
    fn an_unterminated_sequence_swallows_the_rest() {
        assert_eq!(unescape_enriched("a\x1b(T@never closed"), "a");
        assert_eq!(unescape_enriched("a\x1b(T@trailing\\"), "a");
    }
}
