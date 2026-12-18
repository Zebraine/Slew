use crate::{known, model::*};
use logisim_plugin_api::{
    Shape, Signal,
    interaction::{InputEvent, SpecialKey},
};
use std::collections::VecDeque;

fn push(q: &mut VecDeque<u8>, key: u8) {
    if q.len() < 255 {
        q.push_back(key);
    }
}

pub fn action(q: &mut VecDeque<u8>, id: &str, argument: &str) -> Result<(), String> {
    match id {
        "clear" => q.clear(),
        "keys_hex" => {
            let mut high = None;
            for ch in argument.chars().filter(|c| !c.is_whitespace()) {
                let n = ch.to_digit(16).ok_or("Invalid hex digit.")? as u8;
                if let Some(h) = high.take() {
                    push(q, h | n);
                } else {
                    high = Some(n << 4);
                }
            }
            if high.is_some() {
                return Err("Expected complete hex byte pairs.".into());
            }
        }
        "input" => {
            let event: InputEvent = serde_json::from_str(argument).map_err(|e| e.to_string())?;
            if matches!(event, InputEvent::Key { .. } | InputEvent::ReleaseAll {}) {
                return Ok(());
            }
            event.validate_for(&crate::interaction().keyboards[0])?;
            match event {
                InputEvent::Text { text } => {
                    for byte in text.replace("\r\n", "\n").bytes() {
                        match byte {
                            b' '..=b'~' | b'\n' | b'\t' | 8 => push(q, byte),
                            127 => push(q, 8),
                            _ => {}
                        }
                    }
                }
                InputEvent::Special { key } => push(
                    q,
                    match key {
                        SpecialKey::ArrowUp => 0x80,
                        SpecialKey::ArrowDown => 0x81,
                        SpecialKey::ArrowLeft => 0x82,
                        SpecialKey::ArrowRight => 0x83,
                        SpecialKey::Home => 0x84,
                        SpecialKey::End => 0x85,
                        SpecialKey::Delete => 0x86,
                        SpecialKey::Backspace => 8,
                        SpecialKey::Tab => 9,
                        SpecialKey::Enter => 10,
                        SpecialKey::Escape => 27,
                    },
                ),
                InputEvent::Ctrl { key } => push(q, key.name().as_bytes()[0] - b'A' + 1),
                _ => {}
            }
        }
        _ => return Err("Unknown keyboard action.".into()),
    }
    Ok(())
}

pub fn outputs(q: &VecDeque<u8>, i: &[Signal], no_graphics: bool) -> (u32, Vec<Shape>) {
    let value = match (known(i[2]), known(i[3])) {
        (Some(1), Some(0)) => q.front().copied().unwrap_or(0).into(),
        (Some(1), Some(1)) => ((q.len() as u32) << 8) | u32::from(!q.is_empty()),
        _ => 0,
    };
    if no_graphics {
        return (value, vec![]);
    }
    let front = q
        .front()
        .map_or_else(|| "--".to_string(), |k| format!("0x{k:02X}"));
    let mut g = vec![
        text(48, 37, 13, WHITE, format!("FIFO: {}/255", q.len())),
        text(48, 61, 11, MUTED, "Front"),
        text(98, 61, 11, MINT, front),
        Shape::Rect {
            min: [48, 88],
            max: [190, 94],
            fill: [32, 54, 78, 255],
            stroke: MUTED,
        },
    ];
    if !q.is_empty() {
        g.push(Shape::Rect {
            min: [48, 88],
            max: [48 + (142 * q.len() as i32 + 254) / 255, 94],
            fill: MINT,
            stroke: MINT,
        });
    }
    (value, g)
}
