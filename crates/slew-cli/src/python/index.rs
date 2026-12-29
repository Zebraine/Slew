//! Compact Markdown API index derived deterministically from the embedded slew.pyi stub.
use std::fmt::Write;

const SCHEMA_MARKER: &str = "# === Protocol Types and Payload Schemas ===";

struct TopFunc {
    name: String,
    line: usize,
    params: String,
    returns: String,
    summary: String,
}

struct MethodEntry {
    name: String,
    line: usize,
    params: String,
    overloads: usize,
}

struct ClassEntry {
    name: String,
    start: usize,
    end: usize,
    summary: String,
    fields: Vec<String>,
    methods: Vec<MethodEntry>,
}

/// Generate a compact, single-pass Markdown overview of the public Python SDK
/// directly from `slew.pyi`, omitting verbose TypedDict bodies.
pub fn render(stubs: &str) -> String {
    let lines: Vec<&str> = stubs.lines().collect();
    let schema_start = lines
        .iter()
        .position(|line| line.trim() == SCHEMA_MARKER)
        .unwrap_or(lines.len());

    let mut funcs = Vec::new();
    let mut classes = Vec::new();
    let mut i = 0;

    while i < schema_start {
        let line = lines[i];
        if line.starts_with("def ") {
            let start = i;
            let sig = collect_signature(&lines, &mut i, schema_start);
            if let Some((name, params, returns)) = parse_def(&sig)
                && !name.starts_with('_')
            {
                let summary = read_docstring(&lines, i, 4);
                funcs.push(TopFunc {
                    name,
                    line: start + 1,
                    params,
                    returns,
                    summary,
                });
            }
            continue;
        }
        if line.starts_with("class ") {
            let start = i;
            let name = parse_class_name(line);
            i += 1;
            let end = class_end(&lines, i, schema_start);
            if let Some(name) = name
                && !name.starts_with('_')
            {
                let summary = read_docstring(&lines, start + 1, 4);
                let (fields, methods) = parse_class_body(&lines, start + 1, end);
                classes.push(ClassEntry {
                    name,
                    start: start + 1,
                    end,
                    summary,
                    fields,
                    methods,
                });
            }
            i = end;
            continue;
        }
        i += 1;
    }

    let (public_aliases, public_typed_dicts, internal_types) = count_schemas(&lines, schema_start);

    let mut out = String::with_capacity(8192);
    writeln!(out, "# Slew Python SDK API Index").unwrap();
    writeln!(out).unwrap();
    writeln!(
        out,
        "Compact index generated from `slew.pyi` ({} lines). Use this overview first, then `rg \"def <name>\" slew.pyi` or Pyright for exact parameter types and TypedDict fields.",
        lines.len()
    )
    .unwrap();
    writeln!(out).unwrap();
    writeln!(out, "## Entry Points & Helpers").unwrap();
    writeln!(out).unwrap();
    for f in &funcs {
        let ret = if f.returns.is_empty() {
            String::new()
        } else {
            format!(" -> {}", f.returns)
        };
        if f.summary.is_empty() {
            writeln!(out, "- `{}({}){}` (L{})", f.name, f.params, ret, f.line).unwrap();
        } else {
            writeln!(
                out,
                "- `{}({}){}` (L{}) — {}",
                f.name, f.params, ret, f.line, f.summary
            )
            .unwrap();
        }
    }

    writeln!(out).unwrap();
    writeln!(out, "## Core Classes").unwrap();
    for c in &classes {
        writeln!(out).unwrap();
        if c.summary.is_empty() {
            writeln!(out, "### `{}` (L{}-L{})", c.name, c.start, c.end).unwrap();
        } else {
            writeln!(
                out,
                "### `{}` (L{}-L{}) — {}",
                c.name, c.start, c.end, c.summary
            )
            .unwrap();
        }
        if !c.fields.is_empty() {
            writeln!(out, "- Fields: `{}`", c.fields.join("`, `")).unwrap();
        }
        if !c.methods.is_empty() {
            let items: Vec<String> = c
                .methods
                .iter()
                .map(|m| {
                    let badge = if m.overloads > 1 {
                        format!(" [{} overloads]", m.overloads)
                    } else {
                        String::new()
                    };
                    format!("`{}({})`{} (L{})", m.name, m.params, badge, m.line)
                })
                .collect();
            writeln!(out, "- Methods: {}", items.join(", ")).unwrap();
        }
    }

    writeln!(out).unwrap();
    writeln!(out, "## Protocol Types & Payload Schemas").unwrap();
    writeln!(out).unwrap();
    writeln!(
        out,
        "- Starts at `slew.pyi` L{} (`{SCHEMA_MARKER}`)",
        schema_start + 1
    )
    .unwrap();
    writeln!(
        out,
        "- Contains {public_aliases} public `TypeAlias` definitions, {public_typed_dicts} public `TypedDict` schemas, and {internal_types} internal `_` wire-op types used by Pyright."
    )
    .unwrap();
    out
}

fn strip_comment(line: &str) -> &str {
    // Stub signatures have no string literals containing `#`, except defaults which
    // only appear as `...` or simple literals; scan outside quotes to be safe.
    let mut quote = None;
    for (idx, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '\'' | '"') => quote = Some(ch),
            (Some(q), c) if q == c => quote = None,
            (None, '#') => return line[..idx].trim_end(),
            _ => {}
        }
    }
    line.trim_end()
}

fn collect_signature(lines: &[&str], i: &mut usize, limit: usize) -> String {
    let mut sig = String::new();
    let mut depth = 0i32;
    while *i < limit {
        let part = strip_comment(lines[*i]).trim();
        if !sig.is_empty() && !part.is_empty() {
            sig.push(' ');
        }
        sig.push_str(part);
        for ch in part.chars() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
        }
        *i += 1;
        if depth <= 0 && part.ends_with(':') {
            break;
        }
    }
    sig
}

fn parse_def(sig: &str) -> Option<(String, String, String)> {
    let rest = sig.strip_prefix("def ")?;
    let open = rest.find('(')?;
    let name = rest[..open].trim().to_owned();
    let after = &rest[open + 1..];
    let mut depth = 1i32;
    let mut close = None;
    for (idx, ch) in after.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let raw_params = &after[..close];
    let params = summarize_params(raw_params);
    let tail = after[close + 1..].trim().trim_end_matches(':').trim();
    let returns = tail
        .strip_prefix("->")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    Some((name, params, returns))
}

fn summarize_params(raw: &str) -> String {
    let mut names = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in raw.chars() {
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                push_param(&mut names, &current);
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    push_param(&mut names, &current);
    names.join(", ")
}

fn push_param(out: &mut Vec<String>, piece: &str) {
    let piece = piece.trim();
    if piece.is_empty() {
        return;
    }
    if piece == "*" || piece == "/" {
        out.push(piece.to_owned());
        return;
    }
    let name = piece
        .split([':', '='])
        .next()
        .unwrap_or(piece)
        .trim()
        .to_owned();
    if matches!(name.as_str(), "self" | "cls") {
        return;
    }
    if piece.contains('=') {
        out.push(format!("{name}=..."));
    } else {
        out.push(name);
    }
}

fn parse_class_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix("class ")?;
    let end = rest.find(['(', ':'])?;
    Some(rest[..end].trim().to_owned())
}

fn class_end(lines: &[&str], mut i: usize, limit: usize) -> usize {
    let mut last_non_empty = i;
    while i < limit {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') {
            break;
        }
        last_non_empty = i + 1;
        i += 1;
    }
    last_non_empty
}

fn read_docstring(lines: &[&str], mut i: usize, indent: usize) -> String {
    let prefix = " ".repeat(indent);
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    let Some(line) = lines.get(i) else {
        return String::new();
    };
    if !line.starts_with(&prefix) {
        return String::new();
    }
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("\"\"\"") else {
        return String::new();
    };
    if let Some(single) = rest.strip_suffix("\"\"\"") {
        return single.trim().to_owned();
    }
    if !rest.trim().is_empty() {
        return rest.trim().to_owned();
    }
    lines
        .get(i + 1)
        .map(|next| next.trim().trim_end_matches("\"\"\"").trim().to_owned())
        .unwrap_or_default()
}

fn parse_class_body(lines: &[&str], start: usize, end: usize) -> (Vec<String>, Vec<MethodEntry>) {
    let mut fields = Vec::new();
    let mut methods: Vec<MethodEntry> = Vec::new();
    let mut i = start;
    let mut in_docstring = false;
    while i < end {
        let line = lines[i];
        let trimmed = line.trim();
        if in_docstring {
            if trimmed.contains("\"\"\"") {
                in_docstring = false;
            }
            i += 1;
            continue;
        }
        if line.starts_with("    \"\"\"") {
            let after = &trimmed[3..];
            if !after.contains("\"\"\"") {
                in_docstring = true;
            }
            i += 1;
            continue;
        }
        if line.starts_with("    def ") {
            let mline = i + 1;
            let sig = collect_signature(lines, &mut i, end);
            if let Some((name, params, _)) = parse_def(&sig)
                && should_include_method(&name)
            {
                if let Some(existing) = methods.iter_mut().find(|m| m.name == name) {
                    existing.overloads += 1;
                } else {
                    methods.push(MethodEntry {
                        name,
                        line: mline,
                        params,
                        overloads: 1,
                    });
                }
            }
            continue;
        }
        if line.starts_with("    ")
            && !line.starts_with("     ")
            && !trimmed.starts_with('@')
            && !trimmed.starts_with('#')
            && trimmed != "..."
            && let Some((lhs, _)) = trimmed.split_once(':')
        {
            let name = lhs.trim();
            if !name.is_empty()
                && !name.starts_with('_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                fields.push(name.to_owned());
            }
        }
        i += 1;
    }
    (fields, methods)
}

fn should_include_method(name: &str) -> bool {
    if !name.starts_with('_') {
        return true;
    }
    matches!(name, "__init__" | "__getitem__")
}

fn count_schemas(lines: &[&str], start: usize) -> (usize, usize, usize) {
    let mut aliases = 0;
    let mut typed_dicts = 0;
    let mut internal = 0;
    for &line in &lines[start..] {
        if line.starts_with("class ") {
            if let Some(name) = parse_class_name(line) {
                if name.starts_with('_') {
                    internal += 1;
                } else {
                    typed_dicts += 1;
                }
            }
        } else if !line.starts_with(' ')
            && !line.starts_with('#')
            && let Some((lhs, rhs)) = line.split_once('=')
        {
            let lhs = lhs.trim();
            if rhs.trim_start().starts_with("TypedDict(") {
                if lhs.starts_with('_') {
                    internal += 1;
                } else {
                    typed_dicts += 1;
                }
            } else if let Some((name, ann)) = lhs.split_once(':')
                && ann.trim() == "TypeAlias"
            {
                if name.trim().starts_with('_') {
                    internal += 1;
                } else {
                    aliases += 1;
                }
            }
        }
    }
    (aliases, typed_dicts, internal)
}
