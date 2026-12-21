use crate::models::{ClipKind, ColorFormats};
use regex::Regex;
use std::sync::OnceLock;

pub struct Classification {
    pub kind: ClipKind,
    pub code_language: Option<String>,
    pub url_domain: Option<String>,
    pub color_info: Option<ColorFormats>,
}

pub fn classify_text(text: &str) -> Classification {
    let trimmed = text.trim();

    // 1. Check Color (HEX / RGB / RGBA / HSL / HSLA)
    if trimmed.len() <= 48 && !trimmed.contains('\n') {
        if let Some(color) = parse_color(trimmed) {
            return Classification {
                kind: ClipKind::Color,
                code_language: None,
                url_domain: None,
                color_info: Some(color),
            };
        }
    }

    // 2. Check single URL
    if !trimmed.contains(char::is_whitespace) && trimmed.len() <= 2048 {
        if let Some(domain) = parse_url_domain(trimmed) {
            return Classification {
                kind: ClipKind::Link,
                code_language: None,
                url_domain: Some(domain),
                color_info: None,
            };
        }
    }

    // 3. Check Code & Language heuristics
    if let Some(lang) = detect_code_language(trimmed) {
        return Classification {
            kind: ClipKind::Code,
            code_language: Some(lang.to_string()),
            url_domain: None,
            color_info: None,
        };
    }

    Classification {
        kind: ClipKind::Text,
        code_language: None,
        url_domain: None,
        color_info: None,
    }
}

pub fn make_preview(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(max_chars.min(256));
    let mut char_count = 0usize;
    let mut truncated = false;
    let mut first_line = true;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if !first_line {
            if char_count + 3 > max_chars {
                truncated = true;
                break;
            }
            out.push_str(" ↵ ");
            char_count += 3;
        }
        first_line = false;

        for ch in line.chars() {
            if char_count >= max_chars {
                truncated = true;
                break;
            }
            out.push(ch);
            char_count += 1;
        }
        if truncated {
            break;
        }
    }

    if out.is_empty() {
        let trimmed = text.trim();
        let mut iter = trimmed.chars();
        for ch in iter.by_ref().take(max_chars) {
            out.push(ch);
        }
        if iter.next().is_some() {
            out.push('…');
        }
        return out;
    }

    if truncated {
        out.push('…');
    }
    out
}

fn parse_url_domain(s: &str) -> Option<String> {
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    let host_port = rest.split(['/', '?', '#']).next()?;
    if host_port.is_empty() || (!host_port.contains('.') && !host_port.starts_with("localhost")) {
        return None;
    }
    Some(host_port.to_lowercase())
}

pub fn parse_color(input: &str) -> Option<ColorFormats> {
    static HEX_RE: OnceLock<Regex> = OnceLock::new();
    static RGB_RE: OnceLock<Regex> = OnceLock::new();
    static HSL_RE: OnceLock<Regex> = OnceLock::new();

    let hex_re = HEX_RE.get_or_init(|| {
        Regex::new(r"^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$").unwrap()
    });
    let rgb_re = RGB_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})(?:\s*,\s*([01](?:\.\d+)?|\.\d+))?\s*\)$",
        )
        .unwrap()
    });
    let hsl_re = HSL_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^hsla?\(\s*(\d{1,3})\s*,\s*(\d{1,3})%\s*,\s*(\d{1,3})%(?:\s*,\s*([01](?:\.\d+)?|\.\d+))?\s*\)$",
        )
        .unwrap()
    });

    if let Some(caps) = hex_re.captures(input) {
        let h = &caps[1];
        let (r, g, b, a) = match h.len() {
            3 => {
                let r = u8::from_str_radix(&h[0..1].repeat(2), 16).ok()?;
                let g = u8::from_str_radix(&h[1..2].repeat(2), 16).ok()?;
                let b = u8::from_str_radix(&h[2..3].repeat(2), 16).ok()?;
                (r, g, b, 1.0f32)
            }
            4 => {
                let r = u8::from_str_radix(&h[0..1].repeat(2), 16).ok()?;
                let g = u8::from_str_radix(&h[1..2].repeat(2), 16).ok()?;
                let b = u8::from_str_radix(&h[2..3].repeat(2), 16).ok()?;
                let alpha = u8::from_str_radix(&h[3..4].repeat(2), 16).ok()?;
                (r, g, b, (alpha as f32 / 255.0 * 100.0).round() / 100.0)
            }
            6 => {
                let r = u8::from_str_radix(&h[0..2], 16).ok()?;
                let g = u8::from_str_radix(&h[2..4], 16).ok()?;
                let b = u8::from_str_radix(&h[4..6], 16).ok()?;
                (r, g, b, 1.0f32)
            }
            8 => {
                let r = u8::from_str_radix(&h[0..2], 16).ok()?;
                let g = u8::from_str_radix(&h[2..4], 16).ok()?;
                let b = u8::from_str_radix(&h[4..6], 16).ok()?;
                let alpha = u8::from_str_radix(&h[6..8], 16).ok()?;
                (r, g, b, (alpha as f32 / 255.0 * 100.0).round() / 100.0)
            }
            _ => return None,
        };
        return Some(build_color_formats(r, g, b, a));
    }

    if let Some(caps) = rgb_re.captures(input) {
        let r: u16 = caps[1].parse().ok()?;
        let g: u16 = caps[2].parse().ok()?;
        let b: u16 = caps[3].parse().ok()?;
        if r > 255 || g > 255 || b > 255 {
            return None;
        }
        let a: f32 = caps
            .get(4)
            .and_then(|m| m.as_str().parse::<f32>().ok())
            .unwrap_or(1.0);
        if !(0.0..=1.0).contains(&a) {
            return None;
        }
        return Some(build_color_formats(r as u8, g as u8, b as u8, a));
    }

    if let Some(caps) = hsl_re.captures(input) {
        let h: u16 = caps[1].parse().ok()?;
        let s: u16 = caps[2].parse().ok()?;
        let l: u16 = caps[3].parse().ok()?;
        if h > 360 || s > 100 || l > 100 {
            return None;
        }
        let a: f32 = caps
            .get(4)
            .and_then(|m| m.as_str().parse::<f32>().ok())
            .unwrap_or(1.0);
        if !(0.0..=1.0).contains(&a) {
            return None;
        }
        let (r, g, b) = hsl_to_rgb(h as f32, s as f32 / 100.0, l as f32 / 100.0);
        return Some(build_color_formats(r, g, b, a));
    }

    None
}

fn build_color_formats(r: u8, g: u8, b: u8, a: f32) -> ColorFormats {
    let (h, s, l) = rgb_to_hsl(r, g, b);
    let hex = if (a - 1.0).abs() < 0.005 {
        format!("#{:02X}{:02X}{:02X}", r, g, b)
    } else {
        let alpha_u8 = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02X}{:02X}{:02X}{:02X}", r, g, b, alpha_u8)
    };
    let rgb = if (a - 1.0).abs() < 0.005 {
        format!("rgb({r}, {g}, {b})")
    } else {
        format!("rgba({r}, {g}, {b}, {:.2})", a)
    };
    let hsl = if (a - 1.0).abs() < 0.005 {
        format!("hsl({h}, {s}%, {l}%)")
    } else {
        format!("hsla({h}, {s}%, {l}%, {:.2})", a)
    };
    ColorFormats {
        hex,
        rgb,
        hsl,
        r,
        g,
        b,
        a,
    }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (u16, u16, u16) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0, 0, (l * 100.0).round() as u16);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rf).abs() < f32::EPSILON {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < f32::EPSILON {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    (
        (h * 360.0).round() as u16 % 360,
        (s * 100.0).round() as u16,
        (l * 100.0).round() as u16,
    )
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s.abs() < f32::EPSILON {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hk = (h % 360.0) / 360.0;
    let to_chan = |mut t: f32| -> u8 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let val = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (val * 255.0).round() as u8
    };
    (
        to_chan(hk + 1.0 / 3.0),
        to_chan(hk),
        to_chan(hk - 1.0 / 3.0),
    )
}

fn prefix_slice(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn detect_code_language(trimmed: &str) -> Option<&'static str> {
    if trimmed.len() < 12 {
        return None;
    }

    // JSON object / array check using zero-DOM IgnoredAny parser (bounded to 512 KB)
    if trimmed.len() <= 512 * 1024
        && ((trimmed.starts_with('{') && trimmed.ends_with('}'))
            || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && serde_json::from_str::<serde::de::IgnoredAny>(trimmed).is_ok()
    {
        return Some("json");
    }

    // Cap heuristic scanning to the first 8 KB so 500 KB+ logs classify in microseconds
    let sample = prefix_slice(trimmed, 8192);

    // HTML / XML
    if (sample.starts_with("<!DOCTYPE html")
        || sample.starts_with("<html")
        || (sample.starts_with('<') && trimmed.ends_with('>') && sample.contains("</")))
        && sample.contains('>')
    {
        return Some("html");
    }

    // SQL: zero-allocation ASCII-case-insensitive verb prefix check first, then inspect full 8 KB sample
    // so multi-column SELECT ... FROM or UPDATE ... SET queries over 512 bytes still classify accurately!
    let starts_sql_verb = |prefix: &str| -> bool {
        sample.len() >= prefix.len()
            && sample.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    };
    if starts_sql_verb("INSERT INTO ")
        || starts_sql_verb("CREATE TABLE ")
        || starts_sql_verb("ALTER TABLE ")
    {
        return Some("sql");
    }
    if starts_sql_verb("SELECT ") {
        let upper = sample.to_ascii_uppercase();
        if upper.contains(" FROM ") || upper.contains("\nFROM ") || upper.contains("\tFROM ") {
            return Some("sql");
        }
    }
    if starts_sql_verb("UPDATE ") {
        let upper = sample.to_ascii_uppercase();
        if upper.contains(" SET ") || upper.contains("\nSET ") || upper.contains("\tSET ") {
            return Some("sql");
        }
    }

    // Rust
    if (sample.contains("fn ") && sample.contains("->") && sample.contains('{'))
        || sample.contains("pub struct ")
        || (sample.contains("impl ") && sample.contains("fn "))
        || sample.contains("use std::")
        || sample.contains("let mut ")
    {
        return Some("rust");
    }

    // Python
    if (sample.contains("def ") && sample.contains("):\n"))
        || (sample.starts_with("import ") && sample.contains("\nfrom "))
        || sample.contains("if __name__ ==")
    {
        return Some("python");
    }

    // TypeScript / JavaScript
    if sample.contains("export function ")
        || sample.contains("export const ")
        || (sample.contains("interface ") && sample.contains('{') && sample.contains(':'))
        || (sample.contains("const ") && sample.contains("=>") && sample.contains('{'))
        || (sample.contains("import {") && sample.contains("} from "))
    {
        return Some("typescript");
    }

    // Shell / PowerShell
    if sample.starts_with("#!/bin/")
        || sample.starts_with("Get-ChildItem")
        || sample.starts_with("Invoke-WebRequest")
        || (sample.contains("sudo ") && sample.contains(" && "))
    {
        return Some("shell");
    }

    // CSS
    if !sample.contains('\n') {
        return None;
    }
    if (sample.contains("display:")
        || sample.contains("background-color:")
        || sample.contains("padding:"))
        && sample.contains('{')
        && sample.contains('}')
        && sample.contains(';')
    {
        return Some("css");
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color_classification() {
        let c = classify_text("#E07036");
        assert_eq!(c.kind, ClipKind::Color);
        let info = c.color_info.unwrap();
        assert_eq!(info.hex, "#E07036");
        assert_eq!(info.r, 224);
        assert_eq!(info.g, 112);
        assert_eq!(info.b, 54);

        let c2 = classify_text("rgb(30, 144, 255)");
        assert_eq!(c2.kind, ClipKind::Color);
        assert_eq!(c2.color_info.unwrap().hex, "#1E90FF");

        // Out-of-bounds alpha must be rejected for HSLA just like RGBA
        assert!(parse_color("hsla(20, 73%, 55%, 1.5)").is_none());
        assert!(parse_color("hsla(20, 73%, 55%, 0.5)").is_some());
    }

    #[test]
    fn test_link_classification() {
        let l = classify_text("https://lan-solo.com/tools/clipon?ref=mac");
        assert_eq!(l.kind, ClipKind::Link);
        assert_eq!(l.url_domain.as_deref(), Some("lan-solo.com"));

        // Text with spaces should not be classified as a single URL
        let t = classify_text("Visit https://lan-solo.com today");
        assert_eq!(t.kind, ClipKind::Text);
    }

    #[test]
    fn test_code_classification() {
        let j = classify_text(r#"{"name": "clipon", "encrypted": true}"#);
        assert_eq!(j.kind, ClipKind::Code);
        assert_eq!(j.code_language.as_deref(), Some("json"));

        let rs = classify_text("pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}");
        assert_eq!(rs.kind, ClipKind::Code);
        assert_eq!(rs.code_language.as_deref(), Some("rust"));

        let sql = classify_text("SELECT id, content FROM clips WHERE is_pinned = 1;");
        assert_eq!(sql.kind, ClipKind::Code);
        assert_eq!(sql.code_language.as_deref(), Some("sql"));

        // Wide multi-column SELECT (> 512 bytes before FROM) must still classify as SQL
        let wide_cols = (0..40)
            .map(|i| format!("column_name_with_descriptor_{i:02}"))
            .collect::<Vec<_>>()
            .join(", ");
        let wide_sql = format!("SELECT {wide_cols} FROM enterprise_audit_events WHERE id = 1;");
        assert!(wide_sql.len() > 600);
        let wide_cls = classify_text(&wide_sql);
        assert_eq!(wide_cls.kind, ClipKind::Code);
        assert_eq!(wide_cls.code_language.as_deref(), Some("sql"));
    }
}
