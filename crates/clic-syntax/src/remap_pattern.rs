//! Shared remap pattern syntax parser and capture-pair validator compiled into
//! both `x-tangent-lab-clic` and `x-tangent-lab-clic-derive`.

/// Maximum number of distinct `{1}`..=`{8}` capture placeholders per remap rule.
pub const MAX_REMAP_CAPTURES: usize = 8;

/// Maximum number of dot-separated segments per remap pattern.
pub const MAX_REMAP_SEGS: usize = 16;

/// Owned counterpart of a remap path segment parsed from a remap pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedRemapSeg {
    /// Concrete literal path segment.
    Literal(String),
    /// 1-indexed positional capture placeholder (`1..=MAX_REMAP_CAPTURES`).
    Capture(u8),
}

/// Parses a remap pattern string (such as `"forwards.{1}.{2}"`, `"f.*"`, or
/// `"serve.forwards.web.to"`) into owned segments.
///
/// Validates syntax, capture indices (`1..=8`), prevents mixing `*` with
/// numbered `{n}` captures inside one pattern, and enforces CLI-safe characters
/// on unquoted segments (and on target alias roots when `is_target` is true).
pub fn parse_remap_pattern(
    raw: &str,
    label: &str,
    is_target: bool,
) -> Result<(Vec<OwnedRemapSeg>, bool), String> {
    if raw.is_empty() {
        return Err(format!("remap `{label}` must not be empty"));
    }
    let mut segs = Vec::new();
    let mut used_star = false;
    let mut used_numbered = false;
    let mut star_idx: u8 = 0;

    let mut rest = raw;
    loop {
        if rest.is_empty() {
            return Err(format!(
                "remap `{label}` contains an empty path segment in `{raw}`"
            ));
        }
        let (seg_str, quoted, after) = if rest.starts_with('"') {
            parse_double_quoted_seg(rest, label, raw)?
        } else if rest.starts_with('\'') {
            parse_single_quoted_seg(rest, label, raw)?
        } else {
            let end = rest.find('.').unwrap_or(rest.len());
            (rest[..end].to_owned(), false, &rest[end..])
        };

        if seg_str.is_empty() {
            return Err(format!(
                "remap `{label}` contains an empty path segment in `{raw}`"
            ));
        }

        let seg = if !quoted {
            if seg_str == "*" {
                if used_numbered {
                    return Err(format!(
                        "remap `{label}` cannot mix `*` and `{{n}}` captures"
                    ));
                }
                used_star = true;
                star_idx = star_idx.saturating_add(1);
                if usize::from(star_idx) > MAX_REMAP_CAPTURES {
                    return Err(format!(
                        "remap `{label}` supports at most {MAX_REMAP_CAPTURES} captures"
                    ));
                }
                OwnedRemapSeg::Capture(star_idx)
            } else if seg_str.starts_with('{') && seg_str.ends_with('}') {
                if used_star {
                    return Err(format!(
                        "remap `{label}` cannot mix `*` and `{{n}}` captures"
                    ));
                }
                let inner = &seg_str[1..seg_str.len() - 1];
                let idx: u8 = inner.parse().map_err(|_| {
                    format!(
                        "invalid capture `{seg_str}` in remap `{label}` (expected `{{1}}`..=`{{{MAX_REMAP_CAPTURES}}}`)"
                    )
                })?;
                if idx == 0 || usize::from(idx) > MAX_REMAP_CAPTURES {
                    return Err(format!(
                        "capture `{{{idx}}}` in remap `{label}` out of range (expected `1..={MAX_REMAP_CAPTURES}`)"
                    ));
                }
                used_numbered = true;
                OwnedRemapSeg::Capture(idx)
            } else {
                if seg_str.contains('{') || seg_str.contains('}') || seg_str.contains('*') {
                    return Err(format!(
                        "capture placeholders in remap `{label}` must occupy a whole segment (`*` or `{{1}}`), found `{seg_str}`"
                    ));
                }
                if seg_str.starts_with('-')
                    || seg_str.contains('=')
                    || seg_str.chars().any(char::is_whitespace)
                {
                    return Err(format!(
                        "remap `{label}` segment `{seg_str}` must not start with `-` or contain `=` or whitespace"
                    ));
                }
                OwnedRemapSeg::Literal(seg_str)
            }
        } else {
            if is_target
                && segs.is_empty()
                && (seg_str.starts_with('-')
                    || seg_str.contains('=')
                    || seg_str.chars().any(char::is_whitespace))
            {
                return Err(format!(
                    "remap alias root `{seg_str}` must not start with `-` or contain `=` or whitespace"
                ));
            }
            OwnedRemapSeg::Literal(seg_str)
        };

        segs.push(seg);
        if segs.len() > MAX_REMAP_SEGS {
            return Err(format!(
                "remap `{label}` exceeds maximum depth of {MAX_REMAP_SEGS} segments"
            ));
        }

        match after.strip_prefix('.') {
            Some(more) => rest = more,
            None if after.is_empty() => break,
            None => {
                return Err(format!(
                    "unexpected characters `{after}` in remap `{label}`: `{raw}`"
                ));
            }
        }
    }

    Ok((segs, used_star))
}

/// Validates that `from` and `to` share an exact `1..=k` capture bijection and
/// do not map a path onto itself.
pub fn validate_remap_pair(
    from: &[OwnedRemapSeg],
    to: &[OwnedRemapSeg],
    from_raw: &str,
    to_raw: &str,
) -> Result<(), String> {
    let mut from_caps = [0u8; MAX_REMAP_CAPTURES];
    let mut to_caps = [0u8; MAX_REMAP_CAPTURES];
    let mut max_cap = 0usize;
    for seg in from {
        if let OwnedRemapSeg::Capture(n) = *seg {
            let idx = (n - 1) as usize;
            if from_caps[idx] > 0 {
                return Err(format!(
                    "duplicate capture `{{{n}}}` in remap source `{from_raw}`"
                ));
            }
            from_caps[idx] = 1;
            if usize::from(n) > max_cap {
                max_cap = usize::from(n);
            }
        }
    }
    for seg in to {
        if let OwnedRemapSeg::Capture(n) = *seg {
            let idx = (n - 1) as usize;
            if to_caps[idx] > 0 {
                return Err(format!(
                    "duplicate capture `{{{n}}}` in remap target `{to_raw}`"
                ));
            }
            to_caps[idx] = 1;
            if usize::from(n) > max_cap {
                max_cap = usize::from(n);
            }
        }
    }
    for i in 0..max_cap {
        let num = i + 1;
        if from_caps[i] == 0 {
            return Err(format!(
                "remap capture `{{{num}}}` is missing from source `{from_raw}`"
            ));
        }
        if to_caps[i] == 0 {
            return Err(format!(
                "remap capture `{{{num}}}` is missing from target `{to_raw}`"
            ));
        }
    }
    if from.len() == to.len()
        && from.iter().zip(to.iter()).all(|(a, b)| match (a, b) {
            (OwnedRemapSeg::Capture(x), OwnedRemapSeg::Capture(y)) => x == y,
            (OwnedRemapSeg::Literal(x), OwnedRemapSeg::Literal(y)) => {
                x.replace('_', "-") == y.replace('_', "-")
            }
            _ => false,
        })
    {
        return Err(format!(
            "remap `{from_raw}` => `{to_raw}` maps a path onto itself"
        ));
    }
    Ok(())
}

fn parse_single_quoted_seg<'a>(
    input: &'a str,
    label: &str,
    raw: &str,
) -> Result<(String, bool, &'a str), String> {
    let Some(end) = input[1..].find('\'') else {
        return Err(format!("unterminated quote in remap `{label}`: `{raw}`"));
    };
    let lit = input[1..=end].to_owned();
    let after = &input[end + 2..];
    Ok((lit, true, after))
}

fn parse_double_quoted_seg<'a>(
    input: &'a str,
    label: &str,
    raw: &str,
) -> Result<(String, bool, &'a str), String> {
    let mut out = String::new();
    let mut chars = input[1..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, true, &input[idx + 2..])),
            '\\' => {
                let Some((_, esc)) = chars.next() else {
                    return Err(format!("unterminated escape in remap `{label}`: `{raw}`"));
                };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{08}'),
                    'f' => out.push('\u{0C}'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            let Some((_, h)) = chars.next() else {
                                return Err(format!(
                                    "invalid `\\u` escape in remap `{label}`: `{raw}`"
                                ));
                            };
                            hex.push(h);
                        }
                        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err(format!(
                                "invalid `\\u` escape in remap `{label}`: `{raw}`"
                            ));
                        }
                        let code = u32::from_str_radix(&hex, 16).map_err(|_| {
                            format!("invalid `\\u` escape in remap `{label}`: `{raw}`")
                        })?;
                        let scalar = char::from_u32(code).ok_or_else(|| {
                            format!("invalid Unicode scalar in remap `{label}`: `{raw}`")
                        })?;
                        out.push(scalar);
                    }
                    other => {
                        return Err(format!(
                            "unsupported escape `\\{other}` in remap `{label}`: `{raw}`"
                        ));
                    }
                }
            }
            other => out.push(other),
        }
    }
    Err(format!("unterminated quote in remap `{label}`: `{raw}`"))
}
