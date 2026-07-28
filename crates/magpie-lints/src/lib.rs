//! Custom lints for the Magpie workspace, run from tests (dev-dependency of
//! the crates they police).
//!
//! `float_money` enforces CLAUDE.md hard rule 1 ("no floats for money") by
//! scanning a crate's source tree for any `f32`/`f64` token outside comments
//! and string literals. It is implemented as a source-level scan rather than a
//! rustc driver plugin so it runs on stable under plain `cargo test`; the
//! policed crates assert `float_money(...)` is empty in a unit test, which CI
//! runs with everything else.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A single lint finding: a float type token in a policed source tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// File the token was found in.
    pub file: PathBuf,
    /// 1-based line number.
    pub line: usize,
    /// The offending token, `f32` or `f64`.
    pub token: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: `{}` — floats may not touch money (CLAUDE.md hard rule 1)",
            self.file.display(),
            self.line,
            self.token
        )
    }
}

/// Scan every `.rs` file under `src_dir` (recursively) and report each
/// `f32`/`f64` token that appears outside comments and string literals.
///
/// An empty result means the crate is float-free.
///
/// # Errors
/// [`io::Error`] if the directory or a source file cannot be read.
pub fn float_money(src_dir: &Path) -> io::Result<Vec<Finding>> {
    let mut findings = Vec::new();
    let mut files = Vec::new();
    collect_rs_files(src_dir, &mut files)?;
    files.sort();
    for file in files {
        let source = fs::read_to_string(&file)?;
        for (line, token) in float_tokens(&source) {
            findings.push(Finding {
                file: file.clone(),
                line,
                token: token.to_owned(),
            });
        }
    }
    Ok(findings)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_rs_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Return `(line_number, token)` for each `f32`/`f64` token in `source`,
/// ignoring line/block comments and string/char literals.
fn float_tokens(source: &str) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut line = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                // Block comments nest in Rust.
                let mut depth = 1;
                i += 2;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'\n' {
                        line += 1;
                        i += 1;
                    } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b'"' => {
                // Ordinary string literal, escapes respected.
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' => i += 2,
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\n' => {
                            line += 1;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
            }
            b'r' | b'b' if !is_ident_char(bytes.get(i.wrapping_sub(1)).copied(), i == 0) => {
                // Raw (r"", r#""#) and byte-raw (br"") strings: no escapes;
                // closed only by a quote followed by the same number of `#`s.
                let start = if bytes[i] == b'b' && bytes.get(i + 1) == Some(&b'r') {
                    i + 2
                } else if bytes[i] == b'r' {
                    i + 1
                } else {
                    i += 1; // plain b"..." — let the `"` arm handle the quote
                    continue;
                };
                let hashes = bytes[start..].iter().take_while(|&&c| c == b'#').count();
                if bytes.get(start + hashes) != Some(&b'"') {
                    i += 1; // not a raw string (e.g. identifier `r` or `br`)
                    continue;
                }
                i = start + hashes + 1;
                while i < bytes.len() {
                    if bytes[i] == b'\n' {
                        line += 1;
                        i += 1;
                    } else if bytes[i] == b'"'
                        && bytes[i + 1..].len() >= hashes
                        && bytes[i + 1..i + 1 + hashes].iter().all(|&c| c == b'#')
                    {
                        i += 1 + hashes;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'\'' => {
                // Char literal or lifetime; skip a possible escaped char and
                // closing quote without treating lifetimes as strings.
                if bytes.get(i + 1) == Some(&b'\\') {
                    i += 2;
                    while i < bytes.len() && bytes[i] != b'\'' {
                        i += 1;
                    }
                    i += 1;
                } else if bytes.get(i + 2) == Some(&b'\'') {
                    i += 3;
                } else {
                    i += 1; // lifetime: just move past the quote
                }
            }
            b'f' if !is_ident_char(bytes.get(i.wrapping_sub(1)).copied(), i == 0) => {
                let rest = &source[i..];
                let token = if rest.starts_with("f32") && !ident_continues(bytes.get(i + 3)) {
                    Some("f32")
                } else if rest.starts_with("f64") && !ident_continues(bytes.get(i + 3)) {
                    Some("f64")
                } else {
                    None
                };
                if let Some(token) = token {
                    out.push((line, token));
                    i += 3;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn is_ident_char(prev: Option<u8>, at_start: bool) -> bool {
    if at_start {
        return false;
    }
    matches!(prev, Some(c) if c == b'_' || c.is_ascii_alphanumeric())
}

fn ident_continues(next: Option<&u8>) -> bool {
    matches!(next, Some(&c) if c == b'_' || c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_float_tokens_finds_plain_types() {
        let src = "pub fn total(a: f64, b: f32) -> f64 { a + b as f64 }\n";
        let tokens = float_tokens(src);
        assert_eq!(tokens, vec![(1, "f64"), (1, "f32"), (1, "f64"), (1, "f64")]);
    }

    #[test]
    fn test_float_tokens_ignores_comments_and_strings() {
        let src = r#"
// f64 in a line comment
/* f32 in a block comment
   /* nested f64 */ still comment f32 */
const MSG: &str = "no f64 here";
const C: char = 'f';
"#;
        assert!(float_tokens(src).is_empty());
    }

    #[test]
    fn test_float_tokens_ignores_raw_strings() {
        // Regression: f64 inside r#"..."# leaked past the plain-quote scanner.
        let src = "let a = r#\"has \"f64\" inside\"#;\nlet b = r\"f32 too\";\nlet c = br#\"f64\"#;\nstruct After(f32);\n";
        assert_eq!(float_tokens(src), vec![(4, "f32")]);
    }

    #[test]
    fn test_float_tokens_ignores_identifier_substrings() {
        let src = "let bf64 = 1; let f64x = 2; let f_64 = 3;\n";
        assert!(float_tokens(src).is_empty());
    }

    #[test]
    fn test_float_tokens_tracks_line_numbers() {
        let src = "struct A;\n\nstruct B(f32);\n";
        assert_eq!(float_tokens(src), vec![(3, "f32")]);
    }
}
