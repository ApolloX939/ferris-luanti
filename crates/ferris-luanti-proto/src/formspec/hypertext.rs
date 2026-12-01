//! The clickable parts of `hypertext[]` markup.
//!
//! Only as much of the markup is read as it takes to find the actions, and
//! tags are accepted or left as text as Luanti's client does
//! (`ParsedText::parse` and `parseTag` in `gui/guiHyperText.cpp`, verified
//! against 5.18.0).

/// A tag: its name and, for an opening `action` tag, its `name` attribute.
struct Tag {
    closing: bool,
    name: String,
    action: Option<String>,
    /// Where the text goes on, after the `>`.
    end: usize,
}

/// Reads a tag whose `<` is just before `start`. `None` if it is not one,
/// which leaves the `<` as ordinary text.
fn tag(chars: &[char], start: usize) -> Option<Tag> {
    let mut at = start;
    // the next character, if there is one
    let next = |at: &mut usize| {
        *at += 1;
        chars.get(*at).copied()
    };
    let mut c = *chars.get(at)?;
    let closing = c == '/';
    if closing {
        c = next(&mut at)?;
    }
    let mut name = String::new();
    while c != ' ' && c != '>' {
        name.push(c);
        c = next(&mut at)?;
    }
    let mut action = None;
    while c != '>' {
        while c == ' ' {
            c = next(&mut at).filter(|&c| c != '=')?;
        }
        let mut attribute = String::new();
        while c != ' ' && c != '=' {
            attribute.push(c);
            c = next(&mut at).filter(|&c| c != '>')?;
        }
        while c == ' ' {
            c = next(&mut at).filter(|&c| c != '>')?;
        }
        if c != '=' {
            return None;
        }
        c = next(&mut at)?;
        let quote = (c == '"' || c == '\'').then_some(c);
        if quote.is_some() {
            c = next(&mut at)?;
        }
        let mut value = String::new();
        let mut escaped = false;
        while escaped
            || match quote {
                Some(quote) => c != quote,
                None => c != '>' && c != ' ',
            }
        {
            if quote.is_some() && !escaped && c == '\\' {
                escaped = true;
            } else {
                escaped = false;
                value.push(c);
            }
            c = next(&mut at)?;
        }
        if quote.is_some() {
            c = next(&mut at)?;
        }
        if attribute == "name" {
            action = Some(value);
        }
    }
    Some(Tag {
        closing,
        name,
        action,
        end: at + 1,
    })
}

/// The names of the `<action name=...>` tags in `markup`, in order.
pub(super) fn actions(markup: &str) -> Vec<String> {
    let chars: Vec<char> = markup.chars().collect();
    let mut found = Vec::new();
    let mut escaped = false;
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        at += 1;
        // the character after a backslash is text, and a line break ends it
        if escaped || c == '\n' || c == '\r' {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '<'
            && let Some(tag) = tag(&chars, at)
        {
            if tag.name == "action" && !tag.closing {
                // an action must have a name, or it is not a tag at all
                let Some(action) = tag.action else {
                    continue;
                };
                found.push(action);
            }
            at = tag.end;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::{Form, Formspec};
    use super::*;

    #[test]
    fn action_tags_are_found_as_the_client_reads_them() {
        assert_eq!(
            actions("a <action name=one>x</action> <b>y</b> <action name=two url=u>z</action>"),
            ["one", "two"]
        );
        assert_eq!(
            actions("<action name=\"with space\">x</action><action url='u' name='q\\'t'>y"),
            ["with space", "q't"]
        );
        assert_eq!(actions("line\n<action  name  =spaced>x"), ["spaced"]);
        // nothing may come between `=` and the value
        assert!(actions("<action name= x>").is_empty());
        // a tag escaped with a backslash is text, and so is a broken one
        assert!(actions("\\<action name=a>x").is_empty());
        assert!(actions("<action>x</action></action>").is_empty());
        assert!(actions("<action url=u>x").is_empty());
        assert!(actions("<action name=\"open>x").is_empty());
        // Luanti does not take a space before the closing bracket
        assert!(actions("<action name=a >x").is_empty());
        // an attribute given twice keeps the later value
        assert_eq!(actions("<action name=a name=b>"), ["b"]);
        // and reading goes on after a tag that failed
        assert_eq!(actions("<x <action name=b>"), ["b"]);
        assert_eq!(actions("< <action name=c>"), ["c"]);
    }

    #[test]
    fn no_markup_can_make_it_panic() {
        for markup in [
            "", "<", "</", "<a", "<a ", "<a b", "<a b=", "<a b='", "\\", "<>",
        ] {
            let _ = actions(markup);
        }
        let mut rng = crate::testutil::Rng::new(0x4a11_0000_0000_0001);
        const BITS: [&str; 10] = ["<", ">", "action", " ", "name", "=", "\"", "'", "\\", "/"];
        for _ in 0..3000 {
            let markup: String = (0..rng.below(30))
                .map(|_| BITS[rng.below(BITS.len())])
                .collect();
            let _ = actions(&markup);
        }
        let _ = actions(&"<a b=c ".repeat(20_000));
    }

    #[test]
    fn clicking_an_action_answers_for_the_hypertext_only_then() {
        // the formspec's own escaping comes off before the markup is read
        let mut form = Form::new(Formspec::parse(
            "field[0,0;1,1;f;;x]hypertext[0,1;4,2;h;<action name=go>Go\\; now</action>]\
             button[0,3;1,1;ok;OK]",
        ));
        assert_eq!(form.actions("h"), ["go"]);
        let sub = form.click_action("h", "go").unwrap();
        assert_eq!(sub.fields["h"], "action:go");
        assert_eq!(sub.fields["f"], "x");
        assert_eq!(sub.fields.len(), 2);
        assert!(!sub.quits());
        assert!(!form.press("ok").unwrap().fields.contains_key("h"));
        assert!(form.click_action("h", "stay").is_none());
        assert!(form.click_action("f", "go").is_none());
        assert!(form.actions("f").is_empty());
    }
}
