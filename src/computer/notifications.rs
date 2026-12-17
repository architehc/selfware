//! Zero-injection cross-platform OS desktop notifications.
//!
//! Dispatches notifications via argv-separated `osascript` on macOS,
//! argv-separated `notify-send` on Linux, and environment-parameterized
//! PowerShell WinRT toast XML DOM text nodes on Windows. All fields are
//! secret-redacted, stripped of control characters, and length-bounded.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::safety::redact::redact_secrets;

/// Maximum title character count after secret redaction and control-char stripping.
pub const MAX_NOTIFY_TITLE_CHARS: usize = 120;
/// Maximum body character count after secret redaction and control-char stripping.
pub const MAX_NOTIFY_BODY_CHARS: usize = 500;

/// Urgency level for desktop notifications.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyUrgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl NotifyUrgency {
    /// Canonical `notify-send --urgency` value.
    pub fn notify_send_level(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::Critical => "critical",
        }
    }
}

/// Redact secrets, strip all control characters (normalizing `\n`/`\r`/`\t` to
/// single spaces), and clamp length to `max_chars`.
pub fn sanitize_notification_field(raw: &str, max_chars: usize) -> String {
    let redacted = redact_secrets(raw);
    let mut cleaned = String::with_capacity(redacted.len().min(max_chars));
    let mut prev_space = false;
    for ch in redacted.chars() {
        let mapped = match ch {
            '\n' | '\r' | '\t' => ' ',
            c if c.is_control() => continue,
            c => c,
        };
        if mapped == ' ' {
            if !prev_space && !cleaned.is_empty() {
                cleaned.push(' ');
            }
            prev_space = true;
        } else {
            cleaned.push(mapped);
            prev_space = false;
        }
    }
    cleaned.trim().chars().take(max_chars).collect()
}

/// Build `osascript` argv passing `title` and `body` strictly as `argv` data
/// after `--` so untrusted text never enters AppleScript source.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn build_macos_notification_args(title: &str, body: &str) -> Vec<String> {
    vec![
        "-e".to_string(),
        "on run argv".to_string(),
        "-e".to_string(),
        "display notification (item 2 of argv) with title (item 1 of argv)".to_string(),
        "-e".to_string(),
        "end run".to_string(),
        "--".to_string(),
        title.to_string(),
        body.to_string(),
    ]
}

/// Build `notify-send` argv with `--` flag terminator before `title` and `body`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn build_linux_notify_send_args(
    title: &str,
    body: &str,
    urgency: NotifyUrgency,
) -> Vec<String> {
    vec![
        "--app-name=selfware".to_string(),
        format!("--urgency={}", urgency.notify_send_level()),
        "--".to_string(),
        title.to_string(),
        body.to_string(),
    ]
}

/// Static PowerShell WinRT Toast notification script reading strictly from
/// `$env:SELFWARE_NOTIFY_TITLE` and `$env:SELFWARE_NOTIFY_BODY` via XML DOM
/// `CreateTextNode` (zero PowerShell or XML string interpolation).
#[cfg_attr(
    not(any(target_os = "linux", target_os = "windows", test)),
    allow(dead_code)
)]
pub(crate) const POWERSHELL_TOAST_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$title = [string]$env:SELFWARE_NOTIFY_TITLE
$body = [string]$env:SELFWARE_NOTIFY_BODY
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
$nodes = $xml.GetElementsByTagName('text')
$null = $nodes.Item(0).AppendChild($xml.CreateTextNode($title))
$null = $nodes.Item(1).AppendChild($xml.CreateTextNode($body))
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Selfware').Show($toast)"#;

/// Build parameterized Windows PowerShell toast `(program, args, env_pairs)`.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "windows", test)),
    allow(dead_code)
)]
pub(crate) fn build_windows_toast_command_spec(
    title: &str,
    body: &str,
) -> (&'static str, Vec<String>, Vec<(&'static str, String)>) {
    (
        "powershell.exe",
        vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            POWERSHELL_TOAST_SCRIPT.to_string(),
        ],
        vec![
            ("SELFWARE_NOTIFY_TITLE", title.to_string()),
            ("SELFWARE_NOTIFY_BODY", body.to_string()),
        ],
    )
}

#[cfg(not(test))]
async fn run_notification_cmd(mut cmd: tokio::process::Command, backend: &str) -> Result<()> {
    cmd.stdin(std::process::Stdio::null());
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output())
        .await
        .map_err(|_| anyhow::anyhow!("notification backend `{backend}` timed out after 5s"))?
        .map_err(|e| anyhow::anyhow!("failed to execute `{backend}`: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "notification backend `{backend}` failed (exit {}): {}",
            output.status,
            redact_secrets(stderr.trim())
        );
    }
    Ok(())
}

/// Send an OS desktop notification with secret redaction and zero command/script injection.
pub async fn send_notification(title: &str, body: &str, urgency: NotifyUrgency) -> Result<()> {
    let raw_title = sanitize_notification_field(title, MAX_NOTIFY_TITLE_CHARS);
    let clean_body = sanitize_notification_field(body, MAX_NOTIFY_BODY_CHARS);
    if clean_body.is_empty() && raw_title.is_empty() {
        bail!("Notification title and body cannot both be empty");
    }
    let clean_title = if raw_title.is_empty() {
        "Selfware".to_string()
    } else {
        raw_title
    };

    #[cfg(test)]
    {
        let _ = build_macos_notification_args(&clean_title, &clean_body);
        let _ = build_linux_notify_send_args(&clean_title, &clean_body, urgency);
        let _ = build_windows_toast_command_spec(&clean_title, &clean_body);
        Ok(())
    }

    #[cfg(all(not(test), target_os = "macos"))]
    {
        let _ = urgency;
        let mut cmd = tokio::process::Command::new("osascript");
        crate::safety::process_env::sanitize_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        cmd.args(build_macos_notification_args(&clean_title, &clean_body));
        run_notification_cmd(cmd, "osascript").await
    }

    #[cfg(all(not(test), target_os = "linux"))]
    {
        let mut cmd = tokio::process::Command::new("notify-send");
        crate::safety::process_env::sanitize_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        cmd.args(build_linux_notify_send_args(
            &clean_title,
            &clean_body,
            urgency,
        ));
        match run_notification_cmd(cmd, "notify-send").await {
            Ok(()) => Ok(()),
            Err(err) if super::xdotool::can_use_wsl_powershell() => {
                let (prog, args, envs) =
                    build_windows_toast_command_spec(&clean_title, &clean_body);
                let mut ps = tokio::process::Command::new(prog);
                crate::safety::process_env::sanitize_command_env_preserve(
                    &mut ps,
                    super::SESSION_ENV_VARS,
                );
                ps.args(args).envs(envs);
                run_notification_cmd(ps, prog).await.map_err(|ps_err| {
                    anyhow::anyhow!("notify-send failed ({err}); WSL toast failed ({ps_err})")
                })
            }
            Err(err) => Err(err),
        }
    }

    #[cfg(all(not(test), target_os = "windows"))]
    {
        let _ = urgency;
        let (prog, args, envs) = build_windows_toast_command_spec(&clean_title, &clean_body);
        let mut cmd = tokio::process::Command::new(prog);
        crate::safety::process_env::sanitize_command_env_preserve(
            &mut cmd,
            super::SESSION_ENV_VARS,
        );
        cmd.args(args).envs(envs);
        run_notification_cmd(cmd, prog).await
    }

    #[cfg(all(
        not(test),
        not(any(target_os = "macos", target_os = "linux", target_os = "windows"))
    ))]
    {
        let _ = urgency;
        bail!("OS desktop notifications are not supported on this platform")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_field_redacts_secrets_strips_control_chars_and_bounds_length() {
        let raw = "Job\x07\x1b[31m done\nAPI_KEY=sk-1234567890abcdefghijklmnop\r\t!";
        let clean = sanitize_notification_field(raw, 200);
        assert!(!clean.contains("sk-1234567890"), "{clean}");
        assert!(!clean.chars().any(|c| c.is_control()), "{clean}");
        assert!(clean.contains("Job"), "{clean}");

        let bounded = sanitize_notification_field(&"a".repeat(600), 50);
        assert_eq!(bounded.chars().count(), 50);
    }

    #[test]
    fn macos_notification_args_never_interpolate_untrusted_text() {
        let evil_title = "\"; do shell script \"touch /tmp/pwn\" --";
        let evil_body = "\" & (do shell script \"id\") & \"";
        let args = build_macos_notification_args(evil_title, evil_body);
        let sep = args.iter().position(|a| a == "--").expect("argv separator");
        for script_part in &args[..sep] {
            assert!(
                !script_part.contains("do shell script"),
                "AppleScript source must be static: {args:?}"
            );
        }
        assert_eq!(args[sep + 1], evil_title);
        assert_eq!(args[sep + 2], evil_body);
    }

    #[test]
    fn linux_and_windows_notification_specs_prevent_flag_and_xml_injection() {
        let linux_args =
            build_linux_notify_send_args("--icon=/etc/passwd", "-u critical", NotifyUrgency::Low);
        assert_eq!(linux_args[1], "--urgency=low");
        assert_eq!(linux_args[2], "--");
        assert_eq!(linux_args[3], "--icon=/etc/passwd");

        let (prog, args, envs) =
            build_windows_toast_command_spec("$(Invoke-Expression 'calc')", "</text><audio/>");
        assert_eq!(prog, "powershell.exe");
        assert!(
            !args[3].contains("Invoke-Expression") && args[3].contains("CreateTextNode"),
            "PowerShell toast script must be static DOM text-node assignment"
        );
        assert_eq!(envs[0].0, "SELFWARE_NOTIFY_TITLE");
        assert_eq!(envs[1].0, "SELFWARE_NOTIFY_BODY");
    }

    #[tokio::test]
    async fn send_notification_succeeds_via_test_stub_and_rejects_empty() {
        send_notification(
            "Schedule ok",
            "nightly backup completed",
            NotifyUrgency::Normal,
        )
        .await
        .expect("non-empty notification succeeds in test stub");
        assert!(send_notification("   \n\x07", "", NotifyUrgency::Low)
            .await
            .is_err());
    }
}
