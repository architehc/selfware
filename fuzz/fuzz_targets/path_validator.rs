#![no_main]
use libfuzzer_sys::fuzz_target;
use selfware::config::SafetyConfig;
use selfware::safety::path_validator::PathValidator;
use std::path::PathBuf;

fuzz_target!(|data: &[u8]| {
    if let Ok(path_str) = std::str::from_utf8(data) {
        let config = SafetyConfig {
            allowed_paths: vec!["/tmp/sandbox".to_string(), ".".to_string()],
            denied_paths: vec![
                "/etc".to_string(),
                "/root".to_string(),
                "**/.env".to_string(),
            ],
            protected_branches: vec!["main".to_string()],
            require_confirmation: vec![],
            strict_permissions: false,
            permissions: vec![],
            trust_gate_tool_results: true,
        };
        let validator = PathValidator::new(&config, PathBuf::from("/tmp/sandbox"));
        let _ = validator.validate(path_str);
    }
});
