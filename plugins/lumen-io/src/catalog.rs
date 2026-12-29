//! Device-local offsets as presented at the tool ports, independent of board address decoding.
use slew_plugin_api::catalog_meta::{AccessMode::*, ActionValidator::*, *};

fn register(
    offset: &str,
    name: &str,
    access: AccessMode,
    description: &str,
    effects: &str,
    example: &str,
) -> RegisterMeta {
    RegisterMeta {
        offset: offset.into(),
        name: name.into(),
        access,
        description: description.into(),
        side_effects: (!effects.is_empty()).then(|| effects.into()),
        example: (!example.is_empty()).then(|| example.into()),
    }
}

fn action(
    id: &str,
    description: &str,
    validator: Option<ActionValidator>,
    example: &str,
) -> ActionMeta {
    ActionMeta {
        action_id: id.into(),
        description: description.into(),
        validator,
        example: (!example.is_empty()).then(|| example.into()),
    }
}

pub fn metadata() -> CatalogMeta {
    CatalogMeta {
        tools: vec![
            ToolMeta {
                tool_id: "ansi_tty".into(),
                summary: "80×25 ANSI terminal. Set en=1 and we=1 to write wdata on rising clk. Read rdata with en=1 and we=0.".into(),
                reset_behavior: Some("Asserting rst clears the screen and restores the default cursor, parser and style. Hold it high to inhibit writes and actions.".into()),
                address_unit: Some("addr register index (3 bits)".into()),
                registers: vec![
                    register("0", "TX", Write, "Send wdata[7:0] to the terminal parser.", "Advances the cursor or processes a control byte.", "Write 0x41 for A, then 0x0a for LF."),
                    register("1", "READY", Read, "Returns 1 while selected for reading.", "", ""),
                    register("4", "CONTROL", Write, "Bit 1 restores default style. Bit 0 clears the screen and homes the cursor.", "Style reset precedes clearing.", "Write 3 to perform both."),
                ],
                actions: vec![action("clear", "Clear the screen, reset parsing and home the cursor.", None, "")],
            },
            ToolMeta {
                tool_id: "pixel_array".into(),
                summary: "160×120 RGB332 display. ctrl_en=1 takes priority over vram_en=1. Read with we=0. Write wdata on rising clk with we=1. Only VRAM uses byte_en.".into(),
                reset_behavior: Some("Asserting rst enables display, clears visible pixels, drawing parameters and presentation count, and inhibits writes while held. Off-screen words survive pin reset.".into()),
                address_unit: Some("byte offset, aligned down to a 32-bit word. Control uses addr[7:2], VRAM uses addr[17:2]".into()),
                registers: vec![
                    register("0x00", "WIDTH", Read, "Control width in pixels (160).", "", ""),
                    register("0x04", "HEIGHT", Read, "Control height in pixels (120).", "", ""),
                    register("0x08", "CONTROL", Write, "Bit 3 sets display enable. Bits 1, 2 and 0 request clear, rectangle fill and present respectively.", "Clear and clipped fill use COLOR before present increments the count.", "Write 0x0d to enable, fill and present."),
                    register("0x0c", "COLOR", Write, "Low byte is R[7:5], G[4:2], B[1:0].", "", "Write 0xe0 for red."),
                    register("0x10", "XY", Write, "X in low 16 bits, Y in high 16 bits.", "", ""),
                    register("0x14", "WH", Write, "Width in low 16 bits, height in high 16 bits.", "", "Write 0x00080010 for 16×8."),
                    register("0x18", "STATUS", Read, "Ready in bit 0 and wrapping presentation count in bits 31:16.", "", ""),
                    register("0x0000..0x4aff", "VRAM", ReadWrite, "With vram_en only, four row-major pixels per little-endian word. Byte address = 160*y+x.", "byte_en bit i writes lane i. Up to 128 nonzero off-screen words are retained.", "byte_en=1 and wdata=0xe0 at addr=0 set the first pixel red."),
                ],
                actions: vec![],
            },
            ToolMeta {
                tool_id: "ext_keyboard".into(),
                summary: "255-byte FIFO. en=1 selects combinational rdata. avail is high whenever the FIFO is nonempty. New bytes beyond capacity are discarded.".into(),
                reset_behavior: Some("Asserting rst empties the FIFO. Held reset inhibits pops and actions.".into()),
                address_unit: Some("addr register index (1 bit)".into()),
                registers: vec![
                    register("0", "DATA", Read, "Front byte or zero if empty.", "Each rising clk with en=1 and addr=0 pops one byte if available.", "Sample rdata before the edge and deassert en after one pop."),
                    register("1", "STATUS", Read, "Bit 0 is nonempty and bits 15:8 hold the byte count.", "No pop.", "0x0201 means two bytes are queued."),
                ],
                actions: vec![
                    action("keys_hex", "Enqueue hex byte pairs. Whitespace is ignored.", Some(HexBytes { max_bytes: 255, allow_whitespace: true }), "41 0a"),
                    action("input", "Send an interaction InputEvent as JSON. Printable ASCII, control letters and special keys enqueue bytes.", Some(KeyboardInputEvent), r#"{"type":"text","text":"A"}"#),
                    action("clear", "Empty the FIFO.", None, ""),
                ],
            },
            ToolMeta {
                tool_id: "rtc_clock".into(),
                summary: "Count rising clk edges even when deselected. Set en=1 for a combinational read selected by sel_rtc.".into(),
                reset_behavior: Some("Asserting rst resets uptime and clears epoch overrides. Counting and actions pause while held.".into()),
                address_unit: Some("sel_rtc selector (1 bit)".into()),
                registers: vec![
                    register("0", "UPTIME", Read, "Low 32 bits of elapsed milliseconds at 1000 rising edges per millisecond.", "", ""),
                    register("1", "EPOCH", Read, "Low 32 bits of UTC Unix seconds. base_epoch plus elapsed seconds unless overridden.", "", ""),
                ],
                actions: vec![
                    action("set_epoch", "Set current simulated Unix seconds without resetting uptime.", Some(IntegerRange { min: 0, max: u32::MAX.into() }), "1767225600"),
                    action("sync_wall_clock", "Latch an explicit UTC sample as WallClockEvent JSON. Time stays at the supplied value until updated or the override clears.", Some(NonEmpty { max_bytes: 1024 }), r#"{"unix_seconds":1767225600}"#),
                ],
            },
            ToolMeta {
                tool_id: "ext_buzzer".into(),
                summary: "Set en=1 and we=1 to write wdata on rising clk. Read with en=1 and we=0. Playback advances on rising clk at 1000 edges per millisecond.".into(),
                reset_behavior: Some("Asserting rst clears playback and the queue, restores 0 Hz and 1 ms, and inhibits sampling while held.".into()),
                address_unit: Some("addr register index (2 bits)".into()),
                registers: vec![
                    register("0", "FREQUENCY", Write, "Zero or frequency clamped to 20..20000 Hz.", "", "Write 440."),
                    register("1", "DURATION", Write, "Duration clamped to 1..10000 ms.", "", "Write 100."),
                    register("2", "COMMAND", Write, "Bit 1 stops and flushes first. Bit 0 triggers play. Bits 3:2 select square, triangle, sine or noise (0..3).", "Play snapshots frequency and duration. A busy device queues up to 255 waiting tones.", "After setting frequency and duration write 9 for sine, or 2 to stop."),
                    register("3", "STATUS", Read, "Bit 0 is playing and bits 15:8 count queued tones.", "", ""),
                ],
                actions: vec![],
            },
        ],
    }
}
