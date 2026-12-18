//! Small shared helpers with no narrower home.
//!
//! Canonical implementations for cross-cutting one-liners that were
//! previously copy-pasted across `cognitive`, `analysis`, and friends.

use anyhow::Result;
use serde::Serialize;
use std::path::Path;

/// Current Unix epoch time in seconds.
///
/// Returns 0 if the system clock is set before the Unix epoch.
pub fn current_timestamp_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Serialize `value` as pretty JSON and write it to `path`, creating parent
/// directories as needed.
pub fn save_json_pretty<T: Serialize + ?Sized>(value: &T, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let json = serde_json::to_string_pretty(value)?;
    crate::session::checkpoint::write_bytes_atomically(path, json.as_bytes(), 0o644)?;
    Ok(())
}

/// Maximum raw payload size for OSC 52 terminal clipboard fallback (~100 KB base64).
pub const MAX_OSC52_TEXT_BYTES: usize = 74_994;

/// Build a bounded, base64-encoded OSC 52 clipboard escape sequence (`\x1b]52;c;<b64>\x07`).
pub(crate) fn build_osc52_sequence(text: &str) -> Result<String> {
    use base64::Engine as _;

    if text.len() > MAX_OSC52_TEXT_BYTES {
        anyhow::bail!(
            "Clipboard text ({} bytes) exceeds OSC 52 terminal limit ({} bytes)",
            text.len(),
            MAX_OSC52_TEXT_BYTES
        );
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    Ok(format!("\x1b]52;c;{encoded}\x07"))
}

fn default_clipboard_candidates() -> &'static [(&'static str, &'static [&'static str])] {
    const WAYLAND_FIRST: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("clip.exe", &[]),
    ];
    const DEFAULT_ORDER: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("wl-copy", &[]),
        ("clip.exe", &[]),
    ];
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        WAYLAND_FIRST
    } else {
        DEFAULT_ORDER
    }
}

async fn copy_to_clipboard_inner<F>(
    text: &str,
    candidates: &[(&str, &[&str])],
    tty_available: bool,
    osc52_writer: F,
) -> anyhow::Result<()>
where
    F: FnOnce(&str) -> anyhow::Result<()>,
{
    use tokio::io::AsyncWriteExt;

    let mut last_tool_err: Option<String> = None;

    for &(bin, args) in candidates {
        let mut cmd = std::process::Command::new(bin);
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            crate::computer::SESSION_ENV_VARS,
        );
        cmd.args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());

        let mut tokio_cmd = tokio::process::Command::from(cmd);
        let mut child =
            match crate::tools::process_guard::spawn_tokio_retry_etxtbsy(&mut tokio_cmd).await {
                Ok(child) => child,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    last_tool_err = Some(format!("Failed to spawn clipboard tool '{bin}': {e}"));
                    continue;
                }
            };

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes()).await;
        }
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            last_tool_err = Some(format!(
                "Clipboard tool '{}' exited with {}: {}",
                bin,
                output.status,
                crate::safety::redact::redact_secrets(stderr.trim())
            ));
            continue;
        }
        return Ok(());
    }

    if tty_available {
        let seq = build_osc52_sequence(text)?;
        return osc52_writer(&seq);
    }

    if let Some(err) = last_tool_err {
        anyhow::bail!("{err}");
    }

    anyhow::bail!(
        "No clipboard tool found (pbcopy, xclip, xsel, wl-copy, or clip.exe) \
         and no interactive TTY available for OSC 52 fallback"
    )
}

/// Copy text to the system clipboard using the first available platform tool
/// (`pbcopy`, `xclip`, `xsel`, `wl-copy`, `clip.exe`) with `SESSION_ENV_VARS`
/// preserved, falling back to bounded OSC 52 on an interactive TTY.
pub async fn copy_to_clipboard(text: &str) -> anyhow::Result<()> {
    use std::io::{IsTerminal, Write};

    let stdout_tty = std::io::stdout().is_terminal();
    let stderr_tty = !stdout_tty && std::io::stderr().is_terminal();
    copy_to_clipboard_inner(
        text,
        default_clipboard_candidates(),
        stdout_tty || stderr_tty,
        |seq| {
            if stdout_tty {
                let mut out = std::io::stdout().lock();
                out.write_all(seq.as_bytes())?;
                out.flush()?;
            } else {
                let mut err = std::io::stderr().lock();
                err.write_all(seq.as_bytes())?;
                err.flush()?;
            }
            Ok(())
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc52_sequence_encodes_base64_and_enforces_byte_bound() {
        let seq = build_osc52_sequence("hello\x1b]0;evil\x07").unwrap();
        assert!(seq.starts_with("\x1b]52;c;"));
        assert!(seq.ends_with('\x07'));
        let payload = &seq[7..seq.len() - 1];
        assert!(payload
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')));

        let at_limit = "a".repeat(MAX_OSC52_TEXT_BYTES);
        assert!(build_osc52_sequence(&at_limit).is_ok());

        let over_limit = "a".repeat(MAX_OSC52_TEXT_BYTES + 1);
        let err = build_osc52_sequence(&over_limit).unwrap_err().to_string();
        assert!(err.contains("exceeds OSC 52 terminal limit"), "{err}");
    }

    #[test]
    fn default_candidates_include_clip_exe_and_unix_tools() {
        let names: Vec<&str> = default_clipboard_candidates()
            .iter()
            .map(|(n, _)| *n)
            .collect();
        for expected in ["pbcopy", "xclip", "xsel", "wl-copy", "clip.exe"] {
            assert!(names.contains(&expected), "missing {expected} in {names:?}");
        }
    }

    #[tokio::test]
    async fn clipboard_inner_falls_back_past_failed_tool_to_osc52_on_tty_and_preserves_display() {
        let missing = &[("__selfware_nonexistent_clip_bin__", &[][..])];

        // Non-TTY without working binary fails honestly
        let no_tty_err = copy_to_clipboard_inner("abc", missing, false, |_| Ok(()))
            .await
            .unwrap_err()
            .to_string();
        assert!(no_tty_err.contains("clip.exe"), "{no_tty_err}");

        // Interactive TTY falls back to bounded OSC 52
        let mut captured = String::new();
        copy_to_clipboard_inner("osc52-ok", missing, true, |s| {
            captured = s.to_string();
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(captured, "\x1b]52;c;b3NjNTItb2s=\x07");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::TempDir::new().unwrap();
            let fail_bin = dir.path().join("fail_clip");
            std::fs::write(&fail_bin, "#!/bin/sh\necho 'no display' >&2\nexit 1\n").unwrap();
            std::fs::set_permissions(&fail_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

            let out_file = dir.path().join("clip_out.txt");
            let ok_bin = dir.path().join("ok_clip");
            std::fs::write(
                &ok_bin,
                format!("#!/bin/sh\ncat > \"{}\"\n", out_file.display()),
            )
            .unwrap();
            std::fs::set_permissions(&ok_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

            let fail_s = fail_bin.to_string_lossy().into_owned();
            let ok_s = ok_bin.to_string_lossy().into_owned();
            let cands: &[(&str, &[&str])] = &[(&fail_s, &[]), (&ok_s, &[])];
            copy_to_clipboard_inner("copied-via-second-candidate", cands, false, |_| Ok(()))
                .await
                .unwrap();
            assert_eq!(
                std::fs::read_to_string(&out_file).unwrap(),
                "copied-via-second-candidate"
            );
        }
    }
}
