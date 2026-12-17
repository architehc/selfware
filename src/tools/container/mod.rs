//! Container Tools (Docker & Podman)
//!
//! Tools for managing containers with automatic runtime detection.
//! Supports both Docker and Podman (CLI-compatible).

mod runtime;
mod tools;
pub(crate) mod validation;

#[cfg(test)]
mod tests;

// Re-export public types
#[cfg(test)]
pub(crate) use runtime::TEST_SELINUX_ENFORCING_OVERRIDE;
pub use runtime::{
    detect_runtime, get_runtime, is_selinux_enforcing, resolve_compose_command,
    resolve_runtime_preference, runtime_capabilities, ComposeCommand, ContainerRuntime,
    RuntimeCapabilities, RuntimePreference, CONTAINER_RUNTIME_OVERRIDE_ENV,
};
pub(crate) use tools::private_dir_mask_mounts_for_host;
pub use tools::{
    security_flags, security_flags_for_runtime, ComposeDown, ComposeUp, ContainerBuild,
    ContainerExec, ContainerImages, ContainerList, ContainerLogs, ContainerPull, ContainerRemove,
    ContainerRun, ContainerStop,
};
pub use validation::{
    is_safe_host_mount, is_valid_memory, is_valid_port, is_valid_user, validate_port_mapping,
    validate_volume_spec, SHELL_METACHARACTERS,
};
