//! Command lines for the two Windows shell integrations.
//!
//! `explorer.exe` parses its own command line: it does not use the CRT rules
//! `std::process::Command` applies to arguments. That difference is why a path
//! with an ampersand or a comma used to be a hazard — so the argument is built
//! here, explicitly, where it can be tested without a Windows machine.

use std::path::Path;

/// The one argument `explorer.exe /select,` needs to select `path`.
///
/// Quoted, because without quotes a folder with a space becomes two arguments.
/// The quotes also keep `&`, `,`, `%`, `^` and `!` literal: explorer performs no
/// shell expansion of its own. A Windows path cannot contain a double quote, so
/// wrapping it can never produce an ambiguous argument.
pub fn reveal_argument(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

/// What `ShellExecuteW`'s return value means, or `None` when it succeeded.
///
/// Values above 32 are instance handles and mean the file was opened. The small
/// documented values are error codes. An unrecognised number is reported with
/// the number rather than guessed at.
pub fn open_result_text(code: isize) -> Option<String> {
    match code {
        n if n > 32 => None,
        0 => Some("Windows ran out of memory while opening the file".to_string()),
        2 => Some("Windows could not find the file".to_string()),
        3 => Some("Windows could not find the folder".to_string()),
        5 => Some("Windows refused access to the file".to_string()),
        26 => Some("the file could not be shared".to_string()),
        27 => Some("the file association is incomplete".to_string()),
        28 => Some("the file took too long to open".to_string()),
        29 => Some("the document failed to open".to_string()),
        30 => Some("the file is busy".to_string()),
        31 => Some(
            "no application on this computer opens KMZ files — install Google Earth, \
             or open the exported file by hand"
                .to_string(),
        ),
        32 => Some("Windows could not start the associated application".to_string()),
        n => Some(format!("Windows could not open the file (code {n})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_path_is_quoted_after_the_switch() {
        assert_eq!(
            reveal_argument(Path::new(r"C:\exports\area.kmz")),
            r#"/select,"C:\exports\area.kmz""#
        );
    }

    #[test]
    fn an_ampersand_comma_or_percent_stays_inside_the_quotes() {
        // Each of these is a metacharacter somewhere: `&` for cmd, `,` for
        // explorer's own switch parsing, `%` for variable expansion.
        for folder in ["a & b", "a,b", "100% done", "^caret", "!bang"] {
            let path = std::path::PathBuf::from(format!(r"C:\exports\{folder}\area.kmz"));
            let arg = reveal_argument(&path);
            assert_eq!(arg, format!("/select,\"C:\\exports\\{folder}\\area.kmz\""));
            assert!(arg.starts_with("/select,\""));
            assert!(arg.ends_with('"'));
            // Exactly two quotes, so explorer cannot see a split argument.
            assert_eq!(arg.matches('"').count(), 2, "{arg}");
        }
    }

    #[test]
    fn a_path_with_spaces_and_unicode_survives() {
        let path = std::path::Path::new(r"C:\Users\me\My Exports\Záhrada 日本\area.kmz");
        assert_eq!(
            reveal_argument(path),
            r#"/select,"C:\Users\me\My Exports\Záhrada 日本\area.kmz""#
        );
    }

    #[test]
    fn a_success_is_anything_above_32() {
        assert_eq!(open_result_text(33), None);
        assert_eq!(open_result_text(42), None);
        assert_eq!(open_result_text(isize::MAX), None);
    }

    #[test]
    fn the_documented_failures_read_as_sentences() {
        assert_eq!(
            open_result_text(2).as_deref(),
            Some("Windows could not find the file")
        );
        assert_eq!(
            open_result_text(5).as_deref(),
            Some("Windows refused access to the file")
        );
        let no_handler = open_result_text(31).unwrap();
        assert!(
            no_handler.contains("Google Earth"),
            "the message should say what to do: {no_handler}"
        );
    }

    #[test]
    fn an_unknown_code_is_reported_rather_than_assumed() {
        let text = open_result_text(7).unwrap();
        assert!(text.contains("code 7"), "{text}");
        // Zero is an error, not a handle: it must never read as success.
        assert!(open_result_text(0).is_some());
    }
}
