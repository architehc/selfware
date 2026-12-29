//! Environment sanitization for spawned child processes.
//!
//! The agent process holds secrets in its environment — `SELFWARE_API_KEY`,
//! and whatever the operator exported (`AWS_*`, `GITHUB_TOKEN`, …). Any child
//! process spawned with the inherited environment can read all of it, so a
//! single compromised subprocess (a hostile MCP server, an injected shell
//! command, the Playwright bridge loading attacker-controlled content) can
//! exfiltrate every credential on the box.
//!
//! `shell_exec` already clears the environment and re-adds a minimal base.
//! This helper centralizes that policy so every spawn site applies the same
//! allowlist and none silently drifts back to inheriting the full env.

/// Clear a command's inherited environment and re-populate the shared
/// non-sensitive allowlist (`DEFAULT_KEEP`: toolchain basics, git
/// identity, proxy/TLS trust, temp locations, terminal type, Rust
/// toolchain homes). Credential-bearing variables (`SELFWARE_API_KEY`,
/// `AWS_*`, tokens) are deliberately absent and never forwarded.
///
/// Call this immediately after constructing the `Command` and BEFORE adding
/// any task-specific variables, so those additions survive the clear.
pub fn sanitize_command_env(cmd: &mut tokio::process::Command) {
    sanitize_command_env_preserve(cmd, &[]);
}

/// Like [`sanitize_command_env`], but additionally re-adds the named
/// variables from the parent environment when present.
///
/// Use this for spawn sites whose child tools legitimately need session
/// state to function — e.g. computer-control tools (xdotool, wmctrl, …)
/// need `DISPLAY`/`WAYLAND_DISPLAY`/`XDG_RUNTIME_DIR`/`XAUTHORITY`/
/// `SSH_AUTH_SOCK` to reach the user's display server. Never pass
/// credential-bearing names (`SELFWARE_API_KEY`, `AWS_*`, tokens) here.
pub fn sanitize_command_env_preserve(cmd: &mut tokio::process::Command, preserve: &[&str]) {
    cmd.env_clear();
    for (key, value) in kept_env(preserve, |key| std::env::var_os(key)) {
        cmd.env(key, value);
    }
}

/// [`sanitize_command_env_preserve`] resolving the keep-list (and the
/// proxy-credential opt-in) from an EXPLICIT parent environment instead of
/// the process env. The production wrappers are this with the live process
/// env; tests use it to exercise the keep-list without mutating the
/// process-global environment (setting `HTTP_PROXY`/`TMPDIR`/… in a
/// parallel test run leaked a fake proxy and a nonexistent temp dir into
/// every concurrently running test).
pub fn sanitize_command_env_from<I, K, V>(
    cmd: &mut tokio::process::Command,
    preserve: &[&str],
    parent_env: I,
) where
    I: IntoIterator<Item = (K, V)>,
    K: Into<std::ffi::OsString>,
    V: Into<std::ffi::OsString>,
{
    let parent: std::collections::HashMap<std::ffi::OsString, std::ffi::OsString> = parent_env
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    cmd.env_clear();
    for (key, value) in kept_env(preserve, |key| {
        parent.get(std::ffi::OsStr::new(key)).cloned()
    }) {
        cmd.env(key, value);
    }
}

/// The variables [`sanitize_command_env_from`] would give a child, as a
/// list: for callers that assemble a whole environment themselves (the
/// evolution arm quarantine, `crate::safety::quarantine`) and then replace
/// locations such as `HOME`.
pub fn sanitized_env_from<I, K, V>(
    preserve: &[&str],
    parent_env: I,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)>
where
    I: IntoIterator<Item = (K, V)>,
    K: Into<std::ffi::OsString>,
    V: Into<std::ffi::OsString>,
{
    let parent: std::collections::HashMap<std::ffi::OsString, std::ffi::OsString> = parent_env
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    kept_env(preserve, |key| {
        parent.get(std::ffi::OsStr::new(key)).cloned()
    })
    .into_iter()
    .map(|(k, v)| (std::ffi::OsString::from(k), v))
    .collect()
}

/// Session variables a container runtime CLI (docker/podman) legitimately
/// needs to reach its daemon/socket and read its own configuration: remote
/// or rootless daemon endpoints, the CLI config/context directory, TLS
/// material paths, and the XDG runtime/config/data dirs rootless podman
/// resolves its socket and storage from. These are locations, not
/// credentials (registry auth lives in files under `DOCKER_CONFIG`/`HOME`,
/// which the CLI reads itself). Nothing here is forwarded INTO a container —
/// that only happens via explicit `-e` flags.
pub const CONTAINER_RUNTIME_ENV: &[&str] = &[
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "DOCKER_CERT_PATH",
    "DOCKER_TLS_VERIFY",
    "DOCKER_API_VERSION",
    "DOCKER_BUILDKIT",
    "COMPOSE_FILE",
    "COMPOSE_PROJECT_NAME",
    "CONTAINER_HOST",
    "CONTAINER_CONNECTION",
    "CONTAINERS_CONF",
    "CONTAINERS_REGISTRIES_CONF",
    "CONTAINERS_STORAGE_CONF",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "USER",
];

/// Non-secret GPU, accelerator, and native runtime environment variables
/// preserved when spawning local inference engines (`llama-server`,
/// `strata-inkling`, or backend probes). Credentials and API keys remain
/// stripped by [`env_clear`](std::process::Command::env_clear).
pub const GPU_ENGINE_RUNTIME_ENV: &[&str] = &[
    // NVIDIA CUDA
    "CUDA_PATH",
    "CUDA_VISIBLE_DEVICES",
    "CUDA_DEVICE_ORDER",
    "CUDA_CACHE_PATH",
    "CUDA_MODULE_LOADING",
    // AMD ROCm / HIP
    "ROCR_VISIBLE_DEVICES",
    "HIP_VISIBLE_DEVICES",
    "GPU_DEVICE_ORDINAL",
    "HSA_OVERRIDE_GFX_VERSION",
    "ROCM_PATH",
    "HIP_PATH",
    // Vulkan / Mesa / RADV / MoltenVK / LunarG SDK
    "VULKAN_SDK",
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "VK_LAYER_PATH",
    "GGML_VK_VISIBLE_DEVICES",
    "GGML_VK_DISABLE_F16",
    // Apple Metal
    "GGML_METAL_TENSOR_DISABLE",
    "GGML_METAL_PATH_RESOURCES",
    "MTL_SHADER_VALIDATION",
    // llama.cpp non-secret runtime toggles (e.g. bounded SWA cache)
    "LLAMA_ARG_SWA_FULL",
    // Intel SYCL / oneAPI
    "ONEAPI_ROOT",
    "ONEAPI_DEVICE_SELECTOR",
    "SYCL_CACHE_PERSISTENT",
    // Dynamic library & threading controls for local inference binaries
    "LD_LIBRARY_PATH",
    "DYLD_LIBRARY_PATH",
    "DYLD_FALLBACK_LIBRARY_PATH",
    "OMP_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "MKL_NUM_THREADS",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
];

/// [`sanitize_command_env`] for synchronous spawn sites built on
/// `std::process::Command`: clear the inherited environment and re-add only
/// the shared non-sensitive allowlist.
pub fn sanitize_std_command_env(cmd: &mut std::process::Command) {
    sanitize_std_command_env_preserve(cmd, &[]);
}

/// Sanitize a synchronous local-inference-engine `std::process::Command`,
/// preserving [`GPU_ENGINE_RUNTIME_ENV`] alongside the shared safe allowlist.
pub fn sanitize_std_command_env_for_gpu_engine(cmd: &mut std::process::Command) {
    sanitize_std_command_env_preserve(cmd, GPU_ENGINE_RUNTIME_ENV);
}

/// Sanitize an async local-inference-engine `tokio::process::Command`,
/// preserving [`GPU_ENGINE_RUNTIME_ENV`] alongside the shared safe allowlist.
pub fn sanitize_command_env_for_gpu_engine(cmd: &mut tokio::process::Command) {
    sanitize_command_env_preserve(cmd, GPU_ENGINE_RUNTIME_ENV);
}

/// Builder-chain form of the sanitize helpers, for spawn sites written as a
/// single `Command::new(..).args(..).output()` expression:
///
/// ```ignore
/// Command::new("git").sanitized_env().args(["status"]).output()
/// ```
///
/// Must come FIRST in the chain (right after `Command::new`): it clears the
/// environment, so any `.env(..)` set before it would be dropped.
pub trait SanitizedEnvExt {
    /// Clear the inherited env and re-add the shared allowlist.
    fn sanitized_env(&mut self) -> &mut Self;
    /// As [`SanitizedEnvExt::sanitized_env`] plus the named parent vars.
    fn sanitized_env_preserve(&mut self, preserve: &[&str]) -> &mut Self;
    /// As [`SanitizedEnvExt::sanitized_env`] plus [`GPU_ENGINE_RUNTIME_ENV`]
    /// for local inference engines (CUDA/ROCm/HIP/Vulkan/Metal/SYCL).
    fn sanitized_gpu_env(&mut self) -> &mut Self;
    /// Pin `RUSTUP_TOOLCHAIN` so a workspace `rust-toolchain.toml` (`path = "..."`)
    /// cannot redirect `rustup` proxy shims (`cargo`, `rustc`, `rustfmt`, `rust-analyzer`).
    fn pin_rustup_toolchain(&mut self) -> &mut Self;
}

impl SanitizedEnvExt for std::process::Command {
    fn sanitized_env(&mut self) -> &mut Self {
        sanitize_std_command_env(self);
        self
    }
    fn sanitized_env_preserve(&mut self, preserve: &[&str]) -> &mut Self {
        sanitize_std_command_env_preserve(self, preserve);
        self
    }
    fn sanitized_gpu_env(&mut self) -> &mut Self {
        sanitize_std_command_env_for_gpu_engine(self);
        self
    }
    fn pin_rustup_toolchain(&mut self) -> &mut Self {
        pin_std_rustup_toolchain(self);
        self
    }
}

impl SanitizedEnvExt for tokio::process::Command {
    fn sanitized_env(&mut self) -> &mut Self {
        sanitize_command_env(self);
        self
    }
    fn sanitized_env_preserve(&mut self, preserve: &[&str]) -> &mut Self {
        sanitize_command_env_preserve(self, preserve);
        self
    }
    fn sanitized_gpu_env(&mut self) -> &mut Self {
        sanitize_command_env_for_gpu_engine(self);
        self
    }
    fn pin_rustup_toolchain(&mut self) -> &mut Self {
        pin_rustup_toolchain(self);
        self
    }
}

/// [`sanitize_command_env_preserve`] for synchronous spawn sites built on
/// `std::process::Command` (e.g. backend probes that cannot `.await`).
pub fn sanitize_std_command_env_preserve(cmd: &mut std::process::Command, preserve: &[&str]) {
    cmd.env_clear();
    for (key, value) in kept_env(preserve, |key| std::env::var_os(key)) {
        cmd.env(key, value);
    }
}

/// The baseline kept after `env_clear`: the shared non-sensitive allowlist
/// that every sanitized spawn site forwards. Tools legitimately need these
/// to function (git authorship in clean containers, corporate proxies,
/// custom CA bundles, temp/scratch locations, terminal identity, Rust
/// toolchains in non-default homes) without exposing credentials. Keys not
/// present in the parent environment are simply skipped.
///
/// Proxy URLs may embed `user:password@` userinfo; that userinfo is stripped
/// before forwarding (host:port only) unless the operator opts in with
/// `SELFWARE_FORWARD_PROXY_CREDENTIALS=1` for deployments whose proxy
/// requires authentication.
const DEFAULT_KEEP: &[&str] = &[
    "PATH",
    "Path",
    "HOME",
    "LANG",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TERM",
    "CARGO_HOME",
    "RUSTUP_HOME",
    // Windows system & runtime environment variables required for Winsock2
    // (`mswsock.dll` / `ws2_32.dll` socket creation in `llama-server.exe`),
    // Schannel/CryptoAPI root certificate store resolution (`ALLUSERSPROFILE`),
    // PowerShell module loading (`PSModulePath` for `Invoke-WebRequest`),
    // OpenMP thread detection (`libomp.dll`), and standard command resolution.
    "SystemRoot",
    "SYSTEMROOT",
    "SystemDrive",
    "SYSTEMDRIVE",
    "WINDIR",
    "windir",
    "COMSPEC",
    "ComSpec",
    "PATHEXT",
    "PathExt",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "USERNAME",
    "COMPUTERNAME",
    "PUBLIC",
    "ALLUSERSPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "CommonProgramW6432",
    "PSModulePath",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
];

/// The keep-list applied after `env_clear`: [`DEFAULT_KEEP`] plus any
/// caller-preserved names, resolved from the parent environment via
/// `lookup` (the live process env in production).
fn kept_env<'a>(
    preserve: &'a [&'a str],
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(&'a str, std::ffi::OsString)> {
    let proxy_credentials_opt_in = proxy_credentials_opt_in(&lookup);
    DEFAULT_KEEP
        .iter()
        .copied()
        .chain(preserve.iter().copied())
        .filter_map(|key| {
            lookup(key).map(|value| {
                let value = sanitize_kept_value(key, &value, proxy_credentials_opt_in);
                (key, value)
            })
        })
        .collect()
}

/// Apply per-key sanitization to a kept value before it reaches a child.
///
/// Proxy URLs may embed `user:password@` credentials that would leak to
/// every sanitized child (build scripts included); strip that userinfo
/// unless the operator opted into forwarding credentials verbatim.
fn sanitize_kept_value(
    key: &str,
    value: &std::ffi::OsString,
    forward_proxy_credentials: bool,
) -> std::ffi::OsString {
    if !forward_proxy_credentials
        && matches!(
            key,
            "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "http_proxy" | "https_proxy" | "all_proxy"
        )
    {
        if let Some(s) = value.to_str() {
            if let Some(stripped) = strip_proxy_userinfo(s) {
                return std::ffi::OsString::from(stripped);
            }
        }
    }
    value.clone()
}

/// Strip `user:password@` userinfo from a proxy URL, keeping host:port.
///
/// Only values that carry an explicit `scheme://` marker are treated as
/// URLs; anything else (bare `host:port`, host lists) passes through
/// unchanged, as do URLs without userinfo.
fn strip_proxy_userinfo(value: &str) -> Option<String> {
    let (prefix, rest) = value.split_once("://")?;
    let host_start = rest.find('@')?;
    Some(format!("{prefix}://{}", &rest[host_start + 1..]))
}

/// Whether the operator opted into forwarding proxy URL userinfo verbatim
/// (`SELFWARE_FORWARD_PROXY_CREDENTIALS=1` / `=true`). Deployments whose
/// proxy REQUIRES authentication set this; everyone else keeps the default
/// userinfo-stripping behavior.
fn proxy_credentials_opt_in(lookup: &impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    lookup("SELFWARE_FORWARD_PROXY_CREDENTIALS")
        .and_then(|v| v.into_string().ok())
        .is_some_and(|v| v == "1" || v == "true")
}

/// Mark the agent process non-dumpable (`PR_SET_DUMPABLE = 0` on Linux) so
/// non-root processes running under the same UID — including sanitized child
/// processes — cannot read `/proc/<agent-pid>/environ` or `/proc/<agent-pid>/mem`.
///
/// Without this, [`sanitize_command_env`]'s `env_clear()` only removes secrets
/// (`SELFWARE_API_KEY`, `AWS_*`, `GITHUB_TOKEN`, …) from the child's own
/// `environ`: on Linux the child shares the agent's real/effective UID, and
/// `/proc/<pid>/environ` is readable by any same-UID process so long as the
/// target is dumpable (`fs/proc/base.c:environ_read` checks `mm_access` with
/// `PTRACE_MODE_READ_FSCREDS`). Clearing `dumpable` makes the kernel reassign
/// `/proc/<agent-pid>/environ`, `mem`, `auxv`, `syscall`, and `maps` to
/// `root:root` (`0400`), closing the procfs readback regardless of
/// `kernel.yama.ptrace_scope` (`0` in standard Docker containers and on many
/// distro defaults).
///
/// `PR_SET_DUMPABLE` is reset across `execve`, so child processes remain
/// normally dumpable/debuggable themselves. Operators debugging `selfware`
/// itself with `gdb`/`strace`/core dumps can opt out by setting
/// `SELFWARE_ALLOW_DUMPABLE=1`.
pub fn protect_process_env() {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("SELFWARE_ALLOW_DUMPABLE")
            .and_then(|v| v.into_string().ok())
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        {
            return;
        }
        // SAFETY: `prctl(PR_SET_DUMPABLE, 0, 0, 0, 0)` takes integer flags only,
        // touches no user pointers, and is safe to call from any thread at startup.
        unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        }
    }
}

/// Mark every open file descriptor `>= min_fd` as close-on-exec (`FD_CLOEXEC`).
///
/// Uses only async-signal-safe syscalls (`SYS_close_range` with
/// `CLOSE_RANGE_CLOEXEC` on Linux >= 5.11, falling back to bounded
/// `fcntl(F_GETFD / F_SETFD)`), so it is safe both at single-threaded process
/// startup and inside `CommandExt::pre_exec` between `fork` and `exec`.
///
/// Setting `FD_CLOEXEC` rather than calling `close()` directly preserves
/// descriptors the current process or `std::process`'s `do_exec` status pipe
/// still need prior to `execve`, while guaranteeing the exec'd child never
/// inherits leaked parent descriptors (such as GitHub Actions `Runner.Worker`
/// anonymous IPC pipes, IDE host channels, or sibling test descriptors).
#[cfg(unix)]
pub fn mark_cloexec_from(min_fd: std::os::fd::RawFd) {
    let start = min_fd.max(0);
    #[cfg(target_os = "linux")]
    {
        const CLOSE_RANGE_CLOEXEC: libc::c_uint = 1 << 1;
        // SAFETY: `SYS_close_range` takes integer arguments only and sets
        // `FD_CLOEXEC` in the calling process's descriptor table; async-signal-safe.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                start as libc::c_uint,
                libc::c_uint::MAX,
                CLOSE_RANGE_CLOEXEC,
            )
        };
        if rc == 0 {
            return;
        }
    }
    // Portable Unix fallback (macOS, BSDs, or older/seccomp-filtered Linux).
    // SAFETY: `sysconf` and `fcntl` with integer commands are async-signal-safe.
    let open_max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let upper = if open_max > 0 {
        open_max.clamp(1024, 65_536) as std::os::fd::RawFd
    } else {
        4096
    };
    for fd in start..upper {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags != -1 && (flags & libc::FD_CLOEXEC) == 0 {
                let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

/// Mark all inherited file descriptors above `STDERR_FILENO` (`>= 3`) as
/// `FD_CLOEXEC` at single-threaded process startup so no child process spawned
/// via `posix_spawn` or `fork`/`exec` inherits parent IPC descriptors.
pub fn cloexec_inherited_fds() {
    #[cfg(unix)]
    mark_cloexec_from(3);
}

/// Pin `RUSTUP_TOOLCHAIN` on `cmd` so a `rustup` proxy spawned inside an
/// untrusted directory ignores that directory's `rust-toolchain.toml`.
///
/// `rustup`'s `rust-analyzer`, `cargo`, and `rustc` binaries are proxy shims
/// that walk up from the current directory looking for `rust-toolchain.toml`
/// before dispatching. That file accepts `path = "relative/dir"`, which points
/// the proxy at `<dir>/bin/<tool>` inside the workspace — so spawning
/// `rust-analyzer` with `current_dir(workspace_root)` executes a binary
/// shipped by the repository, even on auto-approved read-only calls (`lsp_*`).
///
/// In `rustup`'s override precedence, `RUSTUP_TOOLCHAIN` beats both directory
/// overrides and `rust-toolchain.toml`. If the operator already exported
/// `RUSTUP_TOOLCHAIN` it is forwarded; otherwise we resolve the active
/// toolchain from `$HOME` (outside the workspace) and pin that, falling back
/// to `"stable"`. Call AFTER [`sanitize_command_env`].
fn resolved_rustup_toolchain() -> std::ffi::OsString {
    std::env::var_os("RUSTUP_TOOLCHAIN")
        .filter(|v| !v.is_empty())
        .or_else(|| default_rustup_toolchain().map(std::ffi::OsString::from))
        .unwrap_or_else(|| std::ffi::OsString::from("stable"))
}

pub fn pin_rustup_toolchain(cmd: &mut tokio::process::Command) {
    cmd.env("RUSTUP_TOOLCHAIN", resolved_rustup_toolchain());
}

/// Synchronous counterpart of [`pin_rustup_toolchain`] for `std::process::Command`.
pub fn pin_std_rustup_toolchain(cmd: &mut std::process::Command) {
    cmd.env("RUSTUP_TOOLCHAIN", resolved_rustup_toolchain());
}

/// Resolve the operator's default `rustup` toolchain name from a safe
/// directory (`$HOME`, never the workspace) and with `RUSTUP_HOME` /
/// `CARGO_HOME` taken from the sanitized keep-list.
///
/// Caches only a positive resolution (`OnceLock<String>`) so a test that
/// temporarily points `HOME` at an isolated empty temp directory before
/// `RUSTUP_HOME` is read can never permanently latch `None` for the rest of
/// the process.
fn default_rustup_toolchain() -> Option<&'static str> {
    static TOOLCHAIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(cached) = TOOLCHAIN.get() {
        return Some(cached.as_str());
    }
    let resolved = (|| -> Option<String> {
        // `$RUSTUP_HOME/settings.toml` holds `default_toolchain = "..."`
        // directly — read it without spawning a child when available.
        let rustup_home = std::env::var_os("RUSTUP_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".rustup")))?;
        let settings =
            crate::tools::file::read_to_string_capped(&rustup_home.join("settings.toml"), 65_536)
                .ok()?;
        for line in settings.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("default_toolchain") {
                let rest = rest.trim_start().strip_prefix('=')?.trim();
                let val = rest.strip_prefix('"')?.strip_suffix('"')?;
                if !val.is_empty() && !val.contains(['/', '\\']) {
                    return Some(val.to_string());
                }
            }
        }
        None
    })()?;
    let _ = TOOLCHAIN.set(resolved);
    TOOLCHAIN.get().map(String::as_str)
}

#[cfg(test)]
#[path = "../../tests/unit/safety/process_env/process_env_test.rs"]
mod tests;
