use super::SDK;
use std::fmt::Write;

// The bundled module keeps annotated fields and public signatures at module
// or class scope. Copy declarations only. Integration tests compare their ASTs
// with Python, so emitting a stub never needs an installed interpreter.
pub(super) fn render() -> String {
    let mut out = String::from(
        "from collections.abc import Sequence\n\
        from contextlib import AbstractContextManager\n\
        from dataclasses import dataclass\n\
        from pathlib import Path\n\
        from typing import Any, Literal, TypeAlias\n\n",
    );
    let mut lines = SDK.lines().peekable();
    while let Some(line) = lines.next() {
        let item = line.strip_prefix("    ").unwrap_or(line);
        if let Some(signature) = item.strip_prefix("def ") {
            if signature.starts_with('_') && !signature.starts_with("__") {
                continue;
            }
            out.push_str(line);
            while !out.ends_with(':') {
                out.push('\n');
                out.push_str(lines.next().expect("complete SDK signature"));
            }
            out.push_str(" ...\n");
        } else if line.starts_with("class ") {
            writeln!(out, "{}", line.replace('"', "")).unwrap();
        } else if line.starts_with(char::is_uppercase)
            && let Some((name, ty)) = line.split_once(" = ")
        {
            writeln!(out, "{name}: TypeAlias = {ty}").unwrap();
        } else if line == "@dataclass"
            || (item == "@classmethod" && lines.peek().is_some_and(|s| !s.contains("def _")))
        {
            writeln!(out, "{line}").unwrap();
        } else if line.starts_with("    ")
            && item.starts_with(char::is_lowercase)
            && item
                .split_once(": ")
                .is_some_and(|(name, _)| !name.contains(' '))
        {
            if let Some((field, _)) = line.split_once(" = field(") {
                writeln!(out, "{field} = ...").unwrap();
            } else {
                writeln!(out, "{line}").unwrap();
            }
        }
    }
    out
}
