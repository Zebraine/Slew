//! Optional module-owned operating notes for circuit authors.
use slew_plugin_api::catalog_meta::*;

pub fn metadata() -> CatalogMeta {
    CatalogMeta {
        tools: vec![
            ToolMeta {
                tool_id: "register-file".into(),
                summary: "32 × 32-bit RegisterFile. read-a and read-b select asynchronous outputs a and b. With enable asserted, capture w at write on the rising edge of clock by default. trigger also supports falling, high or low. A floating or erroneous enable counts as asserted. x0 is hardwired to zero.".into(),
                reset_behavior: Some("No reset terminal. Simulation reset initializes all 32 words to zero.".into()),
                address_unit: Some("5-bit register index".into()),
                registers: vec![
                    RegisterMeta {
                        offset: "0".into(), name: "x0".into(), access: AccessMode::Read,
                        description: "Always zero. Hardware writes are ignored.".into(),
                        side_effects: None, example: None,
                    },
                    RegisterMeta {
                        offset: "1..31".into(), name: "x1..x31".into(), access: AccessMode::ReadWrite,
                        description: "32-bit runtime words. An enabled write to an unknown address makes x1 through x31 unknown.".into(),
                        side_effects: None, example: Some("Set write=1, w=42 and enable=1, then raise clock.".into()),
                    },
                ],
                actions: vec![ActionMeta {
                    action_id: "write".into(),
                    description: "Write a decimal register index 1..31 and hexadecimal word separated by whitespace, or use image followed by exactly 32 hexadecimal words in index order (x0 ignored).".into(),
                    validator: Some(ActionValidator::NonEmpty { max_bytes: 1024 }),
                    example: Some("1 DEADBEEF".into()),
                }],
            },
            ToolMeta {
                tool_id: "riscv-probe".into(),
                summary: "Combinational RISC-V disassembler. Connect the 32-bit instruction word to instruction. The probe displays the decoded instruction and drives no outputs.".into(),
                reset_behavior: Some("Stateless. The display follows the input.".into()),
                ..Default::default()
            },
        ],
    }
}
