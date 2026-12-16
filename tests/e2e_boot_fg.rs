//! Opaque-box, requirement-driven, CI-safe E2E test suite for cross-device
//! FunctionGemma (`boot-assistant`) tooling, guardrails, `boot` -> `guide` flows,
//! mobile compatibility, and pure-Rust `NativeGemma3Engine` execution.
//!
//! Compiles and runs identically under `--no-default-features`, default features,
//! and `--all-features` with zero private-module coupling.

#[path = "e2e_boot_fg/helpers.rs"]
mod helpers;
#[path = "e2e_boot_fg/tier1_cli_and_schemas.rs"]
mod tier1_cli_and_schemas;
#[path = "e2e_boot_fg/tier2_parser_guardrail_sim.rs"]
mod tier2_parser_guardrail_sim;
#[path = "e2e_boot_fg/tier3_cross_device_flows.rs"]
mod tier3_cross_device_flows;
#[path = "e2e_boot_fg/tier4_runtime_and_disk.rs"]
mod tier4_runtime_and_disk;
