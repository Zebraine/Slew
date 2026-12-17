//! Only validated core Wasm32 reaches the compiler or its native artifact cache.
use super::{Result, backend, check_binary, error};
use logisim_plugin_api::ABI_ENTRY;
use wasmparser::{ExternalKind, Parser, Payload, Validator, WasmFeatures};

#[derive(Clone, Copy)]
pub(super) struct Validated<'a>(&'a [u8]);

impl<'a> Validated<'a> {
    pub(super) fn bytes(self) -> &'a [u8] {
        self.0
    }
}

pub(super) fn validate(bytes: &[u8]) -> Result<Validated<'_>> {
    timed!("admission_validation", validate_module(bytes))?;
    Ok(Validated(bytes))
}

fn validate_module(bytes: &[u8]) -> Result<()> {
    check_binary(bytes)?;
    // Rust emits padded call_indirect indices. Permit that encoding independently
    // of reference types. WASM1 includes the parser's MVP GC_TYPES flag but
    // neither the GC proposal nor reference types. Never inherit proposal defaults.
    let features = WasmFeatures::WASM1
        | WasmFeatures::SIGN_EXTENSION
        | WasmFeatures::SATURATING_FLOAT_TO_INT
        | WasmFeatures::MULTI_VALUE
        | WasmFeatures::BULK_MEMORY
        | WasmFeatures::CALL_INDIRECT_OVERLONG;
    Validator::new_with_features(features)
        .validate_all(bytes)
        .map_err(error)?;
    let mut entry = false;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(error)? {
            Payload::ImportSection(imports) if imports.count() != 0 => {
                return Err("Plugin imports are not supported (including WASI).".into());
            }
            Payload::MemorySection(memories) => {
                for memory in memories {
                    if memory.map_err(error)?.initial > (backend::MEMORY_BYTES / 65536) as u64 {
                        return Err("Plugin memory exceeds 16 MiB.".into());
                    }
                }
            }
            Payload::TableSection(tables) => {
                for table in tables {
                    if table.map_err(error)?.ty.initial > backend::TABLE_ELEMENTS as u64 {
                        return Err("Plugin table exceeds 10000 entries.".into());
                    }
                }
            }
            Payload::ExportSection(exports) => {
                for export in exports {
                    let export = export.map_err(error)?;
                    if export.name.starts_with("logisim_abi") {
                        if export.name != ABI_ENTRY || export.kind != ExternalKind::Func {
                            return Err(format!("Expected only the {ABI_ENTRY} ABI function."));
                        }
                        entry = true;
                    }
                }
            }
            _ => {}
        }
    }
    entry
        .then_some(())
        .ok_or_else(|| format!("Missing {ABI_ENTRY} export."))
}
