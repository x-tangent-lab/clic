//! Shared ASCII `PascalCase` / `snake_case` to `kebab-case` identifier
//! conversion compiled into both `x-tangent-lab-clic` and
//! `x-tangent-lab-clic-derive`.

/// Converts a `PascalCase` or `snake_case` identifier to `kebab-case` using
/// ASCII case boundaries.
pub fn to_kebab_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            out.push('-');
        } else if ch.is_ascii_uppercase() {
            if i > 0 {
                let prev = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase() && next_lower)
                {
                    out.push('-');
                }
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}
