//! Interactive user-context Git Credential Manager (GCM) detection and token retrieval.
//! Resolves Windows security context internally, fails closed, restricts retrieval to GCM directly,
//! and never logs, persists, or passes credentials in argv.
use super::DevError;
use std::fmt;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

const NO_WINDOW: u32 = 0x0800_0000;

/// In-memory GitHub token wrapper that redacts `Debug` output and zeroes bytes on drop.
pub struct Token {
    bytes: Vec<u8>,
}

impl Token {
    pub(crate) fn new(raw: Vec<u8>) -> Result<Self, DevError> {
        if raw.is_empty() || raw.iter().any(|&b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(DevError::AuthRequired);
        }
        Ok(Self { bytes: raw })
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token([redacted])")
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        for b in &mut self.bytes {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GcmStatus {
    pub git_version: String,
    pub gcm_version: String,
    pub credential_helper: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthMode {
    ExistingOnly,
    AllowInteractive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthContext {
    pub is_elevated: bool,
    pub is_system: bool,
}

/// Fail-closed check: unknown (`None`), `SYSTEM`, or elevated contexts are all rejected.
pub fn eval_auth_context(elevated: Option<bool>, is_system: Option<bool>) -> Result<AuthContext, DevError> {
    let sys = is_system.ok_or_else(|| DevError::AuthContextUnknown("account SID query failed".into()))?;
    if sys {
        return Err(DevError::SystemContextBlocked);
    }
    let elev = elevated.ok_or_else(|| DevError::AuthContextUnknown("elevation query failed".into()))?;
    if elev {
        return Err(DevError::ElevatedContextBlocked);
    }
    Ok(AuthContext { is_elevated: false, is_system: false })
}

#[repr(C, align(8))]
struct AlignedTokenUserBuf([u8; 128]);

/// Queries both `TokenUser` (`S-1-5-18`) and `TokenElevation` from one token handle, failing closed on any error.
pub fn current_auth_context() -> Result<AuthContext, DevError> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // Well-known SID S-1-5-18: revision=1, sub_count=1, authority=5 (NT), sub=18.
    const SYSTEM_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 || tok.is_null() {
            return Err(DevError::AuthContextUnknown("OpenProcessToken failed".into()));
        }
        let mut buf = AlignedTokenUserBuf([0u8; 128]);
        let mut len = 0u32;
        let user_ok = GetTokenInformation(tok, TokenUser, buf.0.as_mut_ptr().cast(), size_of::<AlignedTokenUserBuf>() as u32, &mut len);
        let is_system = if user_ok != 0 && (len as usize) >= size_of::<TOKEN_USER>() {
            let user = &*(buf.0.as_ptr() as *const TOKEN_USER);
            if user.User.Sid.is_null() {
                None
            } else {
                Some(EqualSid(user.User.Sid, SYSTEM_SID.as_ptr() as *mut _) != 0)
            }
        } else {
            None
        };
        let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut elen = 0u32;
        let elev_ok = GetTokenInformation(tok, TokenElevation, (&mut elev as *mut TOKEN_ELEVATION).cast(), size_of::<TOKEN_ELEVATION>() as u32, &mut elen);
        CloseHandle(tok);
        let is_elevated = (elev_ok != 0 && (elen as usize) >= size_of::<TOKEN_ELEVATION>()).then_some(elev.TokenIsElevated != 0);
        eval_auth_context(is_elevated, is_system)
    }
}

#[derive(Clone)]
pub struct CmdOutput {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl fmt::Debug for CmdOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CmdOutput")
            .field("success", &self.success)
            .field("code", &self.code)
            .field("stdout", &"[redacted]")
            .field("stderr", &"[redacted]")
            .finish()
    }
}

impl Drop for CmdOutput {
    fn drop(&mut self) {
        for b in &mut self.stdout {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        for b in unsafe { self.stderr.as_bytes_mut() } {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

pub trait CmdRunner {
    fn run(&self, program: &str, args: &[&str], stdin_data: Option<&[u8]>, gcm_interactive: Option<&str>) -> Result<CmdOutput, std::io::Error>;
}

pub struct SystemCmdRunner;

impl CmdRunner for SystemCmdRunner {
    fn run(&self, program: &str, args: &[&str], stdin_data: Option<&[u8]>, gcm_interactive: Option<&str>) -> Result<CmdOutput, std::io::Error> {
        if let Err(e) = current_auth_context() {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.message()));
        }
        let mut cmd = Command::new(program);
        cmd.args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(NO_WINDOW);
        if let Some(mode) = gcm_interactive {
            cmd.env("GCM_INTERACTIVE", mode);
        }
        let mut child = cmd.spawn()?;
        if let (Some(data), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
            let _ = stdin.write_all(data);
        }
        let out = child.wait_with_output()?;
        Ok(CmdOutput {
            success: out.status.success(),
            code: out.status.code(),
            stdout: out.stdout,
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
    }
}

// Advisory check only: `request_token` invokes `git credential-manager get` directly and never runs configured helpers.
pub(super) fn is_gcm_helper(line: &str) -> bool {
    let s = line.trim();
    let s = s.strip_prefix('!').unwrap_or(s).trim_start();
    let tok = if let Some(rest) = s.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else if let Some(rest) = s.strip_prefix('\'') {
        rest.split('\'').next().unwrap_or("")
    } else {
        s.split_whitespace().next().unwrap_or("")
    };
    let name = tok.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    matches!(name.as_str(), "manager" | "manager-core" | "git-credential-manager" | "git-credential-manager.exe" | "git-credential-manager-core" | "git-credential-manager-core.exe")
}

/// Applies Git's empty-string reset rule and returns active helpers after the last blank entry.
pub fn active_credential_helpers(config_stdout: &str) -> Vec<String> {
    let mut active = Vec::new();
    for line in config_stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            active.clear();
        } else {
            active.push(trimmed.to_string());
        }
    }
    active
}

fn check_helper_list(config_stdout: &str, require_present: bool) -> Result<Option<String>, DevError> {
    let active = active_credential_helpers(config_stdout);
    if active.is_empty() {
        return if require_present { Err(DevError::GcmMissing) } else { Ok(None) };
    }
    if !active.iter().all(|h| is_gcm_helper(h)) {
        return Err(DevError::GcmMissing);
    }
    Ok(active.into_iter().next())
}

/// Detects Git for Windows, GCM (`git credential-manager --version`), and verifies only GCM helpers are active.
pub fn detect_gcm(runner: &impl CmdRunner) -> Result<GcmStatus, DevError> {
    detect_gcm_with_context(current_auth_context(), runner)
}

pub(super) fn detect_gcm_with_context(ctx: Result<AuthContext, DevError>, runner: &impl CmdRunner) -> Result<GcmStatus, DevError> {
    let _ = ctx?;
    let git_out = runner.run("git", &["--version"], None, None).map_err(|_| DevError::GitMissing)?;
    if !git_out.success {
        return Err(DevError::GitMissing);
    }
    let git_version = String::from_utf8_lossy(&git_out.stdout).lines().next().unwrap_or("").trim().to_string();
    let gcm_out = runner.run("git", &["credential-manager", "--version"], None, None).map_err(|_| DevError::GcmMissing)?;
    if !gcm_out.success {
        return Err(DevError::GcmMissing);
    }
    let gcm_version = String::from_utf8_lossy(&gcm_out.stdout).lines().next().unwrap_or("").trim().to_string();
    if gcm_version.is_empty() {
        return Err(DevError::GcmMissing);
    }
    let cfg_out = runner.run("git", &["config", "--get-all", "credential.helper"], None, None).map_err(|_| DevError::GcmMissing)?;
    let helper = check_helper_list(&String::from_utf8_lossy(&cfg_out.stdout), true)?.ok_or(DevError::GcmMissing)?;
    if let Ok(url_out) = runner.run("git", &["config", "--get-all", "credential.https://github.com.helper"], None, None) {
        if url_out.success {
            let _ = check_helper_list(&String::from_utf8_lossy(&url_out.stdout), false)?;
        }
    }
    Ok(GcmStatus { git_version, gcm_version, credential_helper: helper })
}

fn extract_password_line(stdout: &[u8]) -> Option<Vec<u8>> {
    for line in stdout.split(|&b| b == b'\n') {
        let trimmed = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(rest) = trimmed.strip_prefix(b"password=") {
            if !rest.is_empty() {
                return Some(rest.to_vec());
            }
        }
    }
    None
}

/// Retrieves a GitHub token strictly through `git credential-manager get` after verifying the real process context.
pub fn request_token(mode: AuthMode, runner: &impl CmdRunner) -> Result<Token, DevError> {
    request_token_with_context(mode, current_auth_context(), runner)
}

pub(super) fn request_token_with_context(mode: AuthMode, ctx: Result<AuthContext, DevError>, runner: &impl CmdRunner) -> Result<Token, DevError> {
    let ctx = ctx?;
    let _ = detect_gcm_with_context(Ok(ctx), runner)?;
    let interactive = match mode {
        AuthMode::ExistingOnly => "never",
        AuthMode::AllowInteractive => "always",
    };
    let req = b"protocol=https\nhost=github.com\n\n";
    // Invoke GCM directly so unrelated credential.helper or URL-scoped helpers can never execute.
    let out = runner.run("git", &["credential-manager", "get"], Some(req), Some(interactive)).map_err(|_| DevError::GcmMissing)?;
    if !out.success {
        return Err(match mode {
            AuthMode::ExistingOnly => DevError::AuthRequired,
            AuthMode::AllowInteractive => DevError::AuthCancelled,
        });
    }
    let raw = extract_password_line(&out.stdout).ok_or(match mode {
        AuthMode::ExistingOnly => DevError::AuthRequired,
        AuthMode::AllowInteractive => DevError::AuthCancelled,
    })?;
    Token::new(raw)
}
