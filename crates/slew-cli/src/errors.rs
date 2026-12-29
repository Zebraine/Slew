//! Stable codes returned by the CLI.
pub(crate) const CODES: &[(&str, &str)] = &[
    ("ambiguous_id", "Qualify the item ID with its circuit."),
    (
        "ambiguous_target",
        "Several targets match. Use an ID or a more specific path.",
    ),
    (
        "breaking_library_update",
        "Review the Pin and parent contact changes before allowing a breaking update.",
    ),
    ("backup_failed", "The original file could not be backed up."),
    (
        "conflict",
        "The destination exists or the expected revision changed.",
    ),
    (
        "deadline_expired",
        "The required predicate did not match by the tick limit.",
    ),
    (
        "interface_mismatch",
        "The circuit interfaces cannot be compared.",
    ),
    ("invalid_action", "The plugin does not accept this action."),
    (
        "invalid_argument",
        "The component kind or plugin action argument is invalid.",
    ),
    (
        "invalid_arguments",
        "Check the command, options, policy or tool input schema.",
    ),
    ("invalid_bundle", "Bundle validation or publication failed."),
    (
        "invalid_checkpoint",
        "The checkpoint is unknown in this session.",
    ),
    (
        "invalid_circuit",
        "The circuit selector cannot be resolved.",
    ),
    (
        "invalid_edit",
        "The operation violates an editing rule. Check op_index, field_path and any selector or Pin details.",
    ),
    ("invalid_hex", "The memory image is invalid."),
    (
        "invalid_input",
        "The input control or its value is invalid.",
    ),
    (
        "invalid_json",
        "The request or file contains malformed JSON.",
    ),
    ("invalid_path", "The simulation instance path is invalid."),
    (
        "invalid_plugin_target",
        "The selected component cannot receive plugin actions.",
    ),
    (
        "invalid_project",
        "The project failed decoding, validation or export.",
    ),
    (
        "invalid_property",
        "A property name or value is invalid for this component.",
    ),
    (
        "invalid_route",
        "Check the guide coordinates, corridor order, endpoint count and style.",
    ),
    (
        "invalid_settings",
        "The preference data or patch is invalid.",
    ),
    (
        "invalid_state",
        "The current simulation state cannot perform this operation.",
    ),
    (
        "invalid_target",
        "Check the target identity, type and port.",
    ),
    ("io", "A file or transport operation failed."),
    (
        "memory_limit",
        "The estimated resident memory would exceed the host budget.",
    ),
    (
        "no_clocks",
        "The selected hierarchy has no clock to advance.",
    ),
    (
        "not_combinational",
        "This circuit cannot use combinational verification.",
    ),
    ("not_found", "The requested file or directory is missing."),
    ("not_settled", "Settle pending propagation first."),
    (
        "partial_project",
        "Loading or converting would omit project data.",
    ),
    (
        "path_outside_root",
        "The path or a link escapes the startup root.",
    ),
    ("plugin_error", "The plugin reported a runtime fault."),
    (
        "plugin_unavailable",
        "The requested Wasm module or definition is unavailable.",
    ),
    (
        "python_unavailable",
        "The host could not start the Python interpreter.",
    ),
    ("read_only", "The selected data cannot be modified."),
    ("resource_limit", "The request exceeds a resource budget."),
    (
        "placement_blocked",
        "No clear instance placement within the requested bounds.",
    ),
    (
        "route_blocked",
        "The requested segment was blocked or a routing search reached its limit.",
    ),
    (
        "script_failed",
        "Python exited unsuccessfully. See exit_code, stdout and stderr.",
    ),
    ("script_timeout", "The script exceeded its wall time limit."),
    (
        "session_limit",
        "Close an existing project before opening another.",
    ),
    ("simulation_not_open", "Open the session simulation first."),
    (
        "too_large",
        "The file, request or generated output exceeds its size limit.",
    ),
    ("unavailable", "A required host facility is unavailable."),
    (
        "unknown_session",
        "The session is closed or belongs to another process.",
    ),
    (
        "unknown_setting",
        "The key does not exist in the portable settings catalog.",
    ),
    (
        "unsupported_component",
        "The component does not support this edit.",
    ),
    (
        "unsupported_protocol",
        "Use CLI protocol 2 on every request.",
    ),
    (
        "width_mismatch",
        "The connected ports require incompatible widths.",
    ),
    ("worker_stopped", "A CLI worker stopped unexpectedly."),
];
