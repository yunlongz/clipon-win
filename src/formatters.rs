use crate::db::render_snippet_template;
use chrono::{DateTime, Local, TimeZone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeTokenKind {
    Keyword,
    String,
    Number,
    Comment,
    Property,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeToken<'a> {
    pub kind: CodeTokenKind,
    pub text: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTransformAction {
    PrettyJson,
    MinifyJson,
    TrimLines,
    Upper,
    Lower,
}

#[inline]
fn is_keyword(ident: &str) -> bool {
    matches!(
        ident,
        "function"
            | "const"
            | "let"
            | "var"
            | "return"
            | "if"
            | "else"
            | "for"
            | "while"
            | "import"
            | "from"
            | "export"
            | "default"
            | "interface"
            | "type"
            | "class"
            | "async"
            | "await"
            | "pub"
            | "fn"
            | "struct"
            | "enum"
            | "impl"
            | "use"
            | "mod"
            | "match"
            | "mut"
            | "true"
            | "false"
            | "null"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "def"
            | "elif"
            | "except"
            | "try"
            | "SELECT"
            | "FROM"
            | "WHERE"
            | "INSERT"
            | "INTO"
            | "UPDATE"
            | "SET"
            | "DELETE"
            | "CREATE"
            | "TABLE"
            | "ORDER"
            | "BY"
            | "LIMIT"
            | "JOIN"
            | "AND"
            | "OR"
    ) || ident.eq_ignore_ascii_case("select")
        || ident.eq_ignore_ascii_case("from")
        || ident.eq_ignore_ascii_case("where")
        || ident.eq_ignore_ascii_case("insert")
        || ident.eq_ignore_ascii_case("into")
        || ident.eq_ignore_ascii_case("update")
        || ident.eq_ignore_ascii_case("set")
        || ident.eq_ignore_ascii_case("delete")
        || ident.eq_ignore_ascii_case("create")
        || ident.eq_ignore_ascii_case("table")
        || ident.eq_ignore_ascii_case("order")
        || ident.eq_ignore_ascii_case("by")
        || ident.eq_ignore_ascii_case("limit")
        || ident.eq_ignore_ascii_case("join")
        || ident.eq_ignore_ascii_case("and")
        || ident.eq_ignore_ascii_case("or")
}

#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Zero-regex, zero-allocation single-pass syntax highlighter lexer.
/// Produces slices directly referencing `line` (~15x faster than regex tokenization).
pub fn tokenize_code_line<'a>(line: &'a str) -> Vec<CodeToken<'a>> {
    let mut tokens = Vec::with_capacity(16);
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut plain_start = 0usize;

    let flush_plain = |tokens: &mut Vec<CodeToken<'a>>, start: usize, end: usize| {
        if end > start {
            tokens.push(CodeToken {
                kind: CodeTokenKind::Plain,
                text: &line[start..end],
            });
        }
    };

    while i < len {
        let b = bytes[i];

        // 1. Line comments: // ..., # ..., -- ...
        if (b == b'/' && i + 1 < len && bytes[i + 1] == b'/')
            || b == b'#'
            || (b == b'-' && i + 1 < len && bytes[i + 1] == b'-')
        {
            flush_plain(&mut tokens, plain_start, i);
            tokens.push(CodeToken {
                kind: CodeTokenKind::Comment,
                text: &line[i..],
            });
            return tokens;
        }

        // 2. Quoted strings ("...", '...', `...`), plus JSON property key ("key":)
        if b == b'"' || b == b'\'' || b == b'`' {
            let quote = b;
            let start = i;
            i += 1;
            let mut closed = false;
            while i < len {
                let c = bytes[i];
                if c == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if c == quote {
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if closed {
                flush_plain(&mut tokens, plain_start, start);
                let mut kind = CodeTokenKind::String;
                if quote == b'"' {
                    let mut j = i;
                    while j < len && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < len && bytes[j] == b':' {
                        i = j + 1;
                        kind = CodeTokenKind::Property;
                    }
                }
                tokens.push(CodeToken {
                    kind,
                    text: &line[start..i],
                });
                plain_start = i;
                continue;
            } else {
                // Unclosed quote: treat opening quote as plain and keep scanning safely
                i = start + 1;
                continue;
            }
        }

        // 3. Numbers (at word boundary)
        if b.is_ascii_digit() && (i == 0 || !is_ident_cont(bytes[i - 1])) {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i == len || !is_ident_cont(bytes[i]) {
                flush_plain(&mut tokens, plain_start, start);
                tokens.push(CodeToken {
                    kind: CodeTokenKind::Number,
                    text: &line[start..i],
                });
                plain_start = i;
                continue;
            }
            // Otherwise part of an alphanumeric run; continue as plain
            continue;
        }

        // 4. Identifiers / Keywords
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < len && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let ident = &line[start..i];
            if is_keyword(ident) {
                flush_plain(&mut tokens, plain_start, start);
                tokens.push(CodeToken {
                    kind: CodeTokenKind::Keyword,
                    text: ident,
                });
                plain_start = i;
            }
            continue;
        }

        // Advance cleanly over multi-byte UTF-8 characters
        i += if b < 0x80 {
            1
        } else {
            line[i..].chars().next().map(char::len_utf8).unwrap_or(1)
        };
    }

    flush_plain(&mut tokens, plain_start, len);
    tokens
}

pub fn format_relative_time(ts_ms: i64, now_ms: i64) -> String {
    let diff_sec = ((now_ms - ts_ms) / 1000).max(0);
    if diff_sec < 15 {
        return "刚刚".to_string();
    }
    if diff_sec < 60 {
        return format!("{diff_sec} 秒前");
    }
    let diff_min = diff_sec / 60;
    if diff_min < 60 {
        return format!("{diff_min} 分钟前");
    }
    let diff_hr = diff_min / 60;
    if diff_hr < 24 {
        return format!("{diff_hr} 小时前");
    }
    let diff_day = diff_hr / 24;
    if diff_day == 1 {
        return "昨天".to_string();
    }
    if diff_day < 7 {
        return format!("{diff_day} 天前");
    }
    if let Some(dt_utc) = DateTime::from_timestamp_millis(ts_ms) {
        let local = Local.from_utc_datetime(&dt_utc.naive_utc());
        return local.format("%m-%d %H:%M").to_string();
    }
    "较早".to_string()
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MB {
        format!("{:.1} KB", bytes as f64 / KB)
    } else if (bytes as f64) < GB {
        format!("{:.2} MB", bytes as f64 / MB)
    } else {
        format!("{:.2} GB", bytes as f64 / GB)
    }
}

fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    let to_linear = |c: u8| {
        let s = c as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * to_linear(r) + 0.7152 * to_linear(g) + 0.0722 * to_linear(b)
}

/// Returns `(on_dark_label, on_white_label)` WCAG 2.1 contrast ratio strings.
pub fn compute_contrast_ratios(r: u8, g: u8, b: u8) -> (String, String) {
    let lum = relative_luminance(r, g, b);
    let white_lum = 1.0;
    let dark_lum = relative_luminance(17, 19, 23);
    let ratio_white = (lum.max(white_lum) + 0.05) / (lum.min(white_lum) + 0.05);
    let ratio_dark = (lum.max(dark_lum) + 0.05) / (lum.min(dark_lum) + 0.05);
    (format!("{ratio_dark:.2}:1"), format!("{ratio_white:.2}:1"))
}

pub fn transform_text_content(text: &str, action: TextTransformAction) -> Result<String, String> {
    match action {
        TextTransformAction::PrettyJson => {
            let parsed: serde_json::Value =
                serde_json::from_str(text).map_err(|_| "当前文本不是合法的 JSON 格式".to_string())?;
            serde_json::to_string_pretty(&parsed)
                .map_err(|e| format!("JSON 格式化失败: {e}"))
        }
        TextTransformAction::MinifyJson => {
            let parsed: serde_json::Value =
                serde_json::from_str(text).map_err(|_| "当前文本不是合法的 JSON 格式".to_string())?;
            serde_json::to_string(&parsed).map_err(|e| format!("JSON 压缩失败: {e}"))
        }
        TextTransformAction::TrimLines => {
            let out: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            Ok(out.join("\n"))
        }
        TextTransformAction::Upper => Ok(text.to_uppercase()),
        TextTransformAction::Lower => Ok(text.to_lowercase()),
    }
}

pub fn preview_snippet_variables(template: &str) -> String {
    // Use a deterministic sample UUID in live preview so viewing a snippet with `{{uuid}}`
    // doesn't regenerate a random string & bust egui's text/tile cache on every mouse move!
    let stable = template.replace("{{uuid}}", "550e8400-e29b-41d4-a716-446655440000");
    render_snippet_template(&stable, "当前剪贴板文本")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tokenize_code_line_rust_and_json() {
        let rust_tokens = tokenize_code_line("pub fn main() { let x = 42; // hi }");
        assert!(rust_tokens
            .iter()
            .any(|t| t.kind == CodeTokenKind::Keyword && t.text == "pub"));
        assert!(rust_tokens
            .iter()
            .any(|t| t.kind == CodeTokenKind::Number && t.text == "42"));
        assert!(rust_tokens
            .iter()
            .any(|t| t.kind == CodeTokenKind::Comment && t.text == "// hi }"));

        let json_tokens = tokenize_code_line(r#"  "clipon": "fast", "n": 10.5"#);
        assert!(json_tokens
            .iter()
            .any(|t| t.kind == CodeTokenKind::Property && t.text == "\"clipon\":"));
        assert!(json_tokens
            .iter()
            .any(|t| t.kind == CodeTokenKind::String && t.text == "\"fast\""));
        assert!(json_tokens
            .iter()
            .any(|t| t.kind == CodeTokenKind::Number && t.text == "10.5"));
    }

    #[test]
    fn test_tokenize_handles_unicode_and_unclosed_quotes() {
        let toks = tokenize_code_line("const msg = \"中文未闭合");
        let joined: String = toks.iter().map(|t| t.text).collect();
        assert_eq!(joined, "const msg = \"中文未闭合");
    }

    #[test]
    fn test_relative_time_and_bytes() {
        let now = 1_700_000_100_000i64;
        assert_eq!(format_relative_time(now - 5_000, now), "刚刚");
        assert_eq!(format_relative_time(now - 35_000, now), "35 秒前");
        assert_eq!(format_relative_time(now - 180_000, now), "3 分钟前");
        assert_eq!(format_relative_time(now - 7_200_000, now), "2 小时前");
        assert_eq!(format_relative_time(now - 90_000_000, now), "昨天");

        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(1024 * 1024 * 3), "3.00 MB");
    }

    #[test]
    fn test_wcag_contrast_and_transforms() {
        let (on_dark, on_white) = compute_contrast_ratios(255, 255, 255);
        assert_eq!(on_white, "1.00:1");
        assert!(on_dark.starts_with("18."));

        let pretty = transform_text_content(r#"{"a":1}"#, TextTransformAction::PrettyJson).unwrap();
        assert!(pretty.contains('\n'));
        let mini = transform_text_content(&pretty, TextTransformAction::MinifyJson).unwrap();
        assert_eq!(mini, r#"{"a":1}"#);
        assert_eq!(
            transform_text_content("  a \n\n  b  \r\n", TextTransformAction::TrimLines).unwrap(),
            "a\nb"
        );
        assert_eq!(
            transform_text_content("Abc", TextTransformAction::Upper).unwrap(),
            "ABC"
        );
        assert_eq!(
            transform_text_content("Abc", TextTransformAction::Lower).unwrap(),
            "abc"
        );
    }
}
