//! A command's answer: `ok [HEAD]` and payload lines, or `err REASON`. The
//! only place that writes or reads the `ok`/`err` prefix.

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reply {
    Ok { head: String, lines: Vec<String> },
    Err(String),
}

impl Reply {
    /// `ok`.
    pub(crate) fn ok() -> Self {
        Self::ok_lines("", Vec::new())
    }

    /// `ok HEAD`.
    pub(crate) fn ok_with(head: impl Into<String>) -> Self {
        Self::ok_lines(head, Vec::new())
    }

    /// `ok HEAD`, then one line each.
    pub(crate) fn ok_lines(head: impl Into<String>, lines: Vec<String>) -> Self {
        Self::Ok {
            head: head.into(),
            lines,
        }
    }

    /// `ok N`, then the N lines.
    pub(crate) fn list(lines: Vec<String>) -> Self {
        Self::ok_lines(lines.len().to_string(), lines)
    }

    /// `err REASON`.
    pub(crate) fn err(reason: impl Into<String>) -> Self {
        Self::Err(reason.into())
    }

    /// The reply as it goes on the wire.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Ok { head, lines } => {
                let mut out = "ok".to_owned();
                if !head.is_empty() {
                    out.push(' ');
                    out.push_str(head);
                }
                for line in lines {
                    out.push('\n');
                    out.push_str(line);
                }
                out
            }
            Self::Err(reason) => format!("err {reason}"),
        }
    }
}

/// Whether a reply's text reports success: its first line is `ok` or starts with `ok `.
pub(crate) fn succeeded(text: &str) -> bool {
    let first = text.lines().next().unwrap_or("");
    first == "ok" || first.starts_with("ok ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_render_their_wire_form() {
        assert_eq!(Reply::ok().text(), "ok");
        assert_eq!(Reply::ok_with("idle").text(), "ok idle");
        assert_eq!(Reply::ok_with("").text(), "ok");
        assert_eq!(
            Reply::ok_lines("p 4x4", vec!["1 a".to_owned()]).text(),
            "ok p 4x4\n1 a"
        );
        assert_eq!(
            Reply::ok_lines("", vec!["A".to_owned(), "B".to_owned()]).text(),
            "ok\nA\nB"
        );
        assert_eq!(
            Reply::list(vec!["x".to_owned(), "y".to_owned()]).text(),
            "ok 2\nx\ny"
        );
        assert_eq!(Reply::list(Vec::new()).text(), "ok 0");
        assert_eq!(Reply::err("timeout").text(), "err timeout");
    }

    #[test]
    fn succeeded_reads_the_first_line() {
        assert!(succeeded("ok"));
        assert!(succeeded("ok 1\nx"));
        assert!(succeeded("ok idle"));
        assert!(!succeeded("okay"));
        assert!(!succeeded("err x"));
        assert!(!succeeded(""));
    }
}
