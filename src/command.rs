//! Turns command arguments into text that is readable and hides nothing.
use std::fmt::Write as _;
use std::ops::Range;

/// Text to show literally, except for `escapes`: byte ranges that stand for a
/// character that cannot be shown. They are colored so that literal text which
/// looks like an escape cannot be mistaken for one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Styled {
    pub text: String,
    pub escapes: Vec<Range<usize>>,
}

impl Styled {
    fn push(&mut self, unit: &Unit) {
        match unit {
            Unit::Char(character) => self.text.push(*character),
            Unit::Escape(escape) => {
                let start = self.text.len();
                self.text.push_str(escape);
                self.escapes.push(start..self.text.len());
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Segment {
    /// Consecutive arguments without line breaks, quoted as in a shell.
    Inline(Styled),
    /// One argument with line breaks, unquoted. `index` counts the executable
    /// as 0.
    Block { index: usize, text: Styled },
}

enum Unit {
    Char(char),
    Escape(String),
}

/// Split a command into inline and multi-line parts for display.
#[must_use]
pub fn segments(command: &[String]) -> Vec<Segment> {
    let mut segments = Vec::new();
    for (index, argument) in command.iter().enumerate() {
        let units = decode(argument);
        if units.iter().any(|unit| matches!(unit, Unit::Char('\n'))) {
            let mut text = Styled::default();
            for unit in &units {
                text.push(unit);
            }
            segments.push(Segment::Block { index, text });
        } else if let Some(Segment::Inline(styled)) = segments.last_mut() {
            styled.text.push(' ');
            push_quoted(styled, &units);
        } else {
            let mut styled = Styled::default();
            push_quoted(&mut styled, &units);
            segments.push(Segment::Inline(styled));
        }
    }
    segments
}

/// Undo the caller's reversible notation (`\n`, `\"`, `\\`), but keep escapes
/// for characters that would be invisible or misleading. A backslash that
/// starts no known escape is literal.
fn decode(argument: &str) -> Vec<Unit> {
    let mut units = Vec::new();
    let mut rest = argument;
    while let Some(character) = rest.chars().next() {
        let (unit, length) = if character == '\\' {
            decode_escape(rest).unwrap_or((Unit::Char('\\'), 1))
        } else {
            (visible(character), character.len_utf8())
        };
        units.push(unit);
        rest = rest.get(length..).unwrap_or_default();
    }
    units
}

/// The unit for an escape at the start of `text`, and its length in bytes.
fn decode_escape(text: &str) -> Option<(Unit, usize)> {
    let kind = text.chars().nth(1)?;
    let length = match kind {
        '\\' | '"' => return Some((Unit::Char(kind), 2)),
        'n' => return Some((Unit::Char('\n'), 2)),
        'r' | 't' => 2,
        'x' => 4,
        'u' => text.find('}')? + 1,
        _ => return None,
    };
    let escape = text.get(..length)?;
    let digits = match kind {
        'x' => escape.get(2..)?,
        'u' => escape.strip_prefix("\\u{")?.strip_suffix('}')?,
        _ => "0",
    };
    (!digits.is_empty() && digits.chars().all(|digit| digit.is_ascii_hexdigit()))
        .then(|| (Unit::Escape(escape.to_owned()), length))
}

fn visible(character: char) -> Unit {
    match character {
        ' ' | '\n' => Unit::Char(character),
        '\t' => Unit::Escape("\\t".into()),
        '\r' => Unit::Escape("\\r".into()),
        _ if character.is_whitespace() || character.is_control() => {
            let mut escape = String::new();
            let _ = write!(escape, "\\u{{{:x}}}", u32::from(character));
            Unit::Escape(escape)
        }
        _ => Unit::Char(character),
    }
}

/// Append one argument, in single quotes unless a shell would read it as is.
fn push_quoted(styled: &mut Styled, units: &[Unit]) {
    let plain = !units.is_empty()
        && units.iter().enumerate().all(|(index, unit)| match unit {
            Unit::Char('#' | '~') => index > 0,
            Unit::Char(character) => {
                character.is_alphanumeric() || "_-./:=@%+,^".contains(*character)
            }
            Unit::Escape(_) => false,
        });
    if plain {
        for unit in units {
            styled.push(unit);
        }
        return;
    }
    styled.text.push('\'');
    for unit in units {
        if matches!(unit, Unit::Char('\'')) {
            styled.text.push_str("'\\''");
        } else {
            styled.push(unit);
        }
    }
    styled.text.push('\'');
}

#[cfg(test)]
#[expect(clippy::panic, reason = "tests fail loudly on unexpected values")]
mod tests {
    use super::{Segment, Styled, segments};

    fn command(arguments: &[&str]) -> Vec<Segment> {
        segments(
            &arguments
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        )
    }

    /// Show each escape between guillemets, so tests can see the styling.
    fn mark(styled: &Styled) -> String {
        let mut marked = styled.text.clone();
        for escape in styled.escapes.iter().rev() {
            marked.insert(escape.end, '»');
            marked.insert(escape.start, '«');
        }
        marked
    }

    fn inline(arguments: &[&str]) -> String {
        match command(arguments).as_slice() {
            [Segment::Inline(styled)] => mark(styled),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn ordinary_arguments_are_not_quoted() {
        assert_eq!(
            inline(&["nixos-rebuild", "--flake", "/home/qy1n/nixos#laptop", "a~é"]),
            "nixos-rebuild --flake /home/qy1n/nixos#laptop a~é"
        );
    }

    #[test]
    fn unusual_arguments_keep_their_boundaries() {
        assert_eq!(
            inline(&["a b", "", "it's", "$x", "#c", "~", r"a\\b"]),
            r"'a b' '' 'it'\''s' '$x' '#c' '~' 'a\b'"
        );
    }

    #[test]
    fn hidden_characters_stay_escaped_and_marked() {
        assert_eq!(
            inline(&[r"\t\r\u{202e}\xff"]),
            r"'«\t»«\r»«\u{202e}»«\xff»'"
        );
        assert_eq!(
            inline(&["\t\r\u{a0}\u{2028}\u{1b}\u{7f}"]),
            r"'«\t»«\r»«\u{a0}»«\u{2028}»«\u{1b}»«\u{7f}»'"
        );
    }

    #[test]
    fn literal_text_that_looks_like_an_escape_is_not_marked() {
        assert_eq!(inline(&[r"\\n\\u{1b}\\xff\\t"]), r"'\n\u{1b}\xff\t'");
    }

    #[test]
    fn malformed_escapes_are_literal() {
        for argument in [
            r"\", r"\d", r"\x", r"\xf", r"\xzz", r"\xfé", r"\u", r"\u{", r"\u{}", r"\u{zz}",
            r"\uab}",
        ] {
            assert_eq!(inline(&[argument]), format!("'{argument}'"));
        }
    }

    #[test]
    fn an_argument_with_line_breaks_becomes_a_block() {
        let segments = command(&["ssh", "host", r#"a 'b' \"c\"\n\n\t\\n"#, "x", "y z", "1\n2"]);
        let [
            Segment::Inline(before),
            Segment::Block { index: 2, text },
            Segment::Inline(between),
            Segment::Block {
                index: 5,
                text: last,
            },
        ] = segments.as_slice()
        else {
            panic!("{segments:?}");
        };
        assert_eq!(mark(before), "ssh host");
        assert_eq!(mark(text), "a 'b' \"c\"\n\n«\\t»\\n");
        assert_eq!(mark(between), "x 'y z'");
        assert_eq!(mark(last), "1\n2");
    }
}
