//! Pre-launch Windows Firewall guard.
//!
//! Vic only launches a Victory build after Windows Firewall is enabled and
//! both inbound and outbound block rules exist for that build's executable.
//! The actual inspection and repair run in PowerShell because the Windows
//! Firewall COM API would otherwise require a large amount of unsafe FFI.

use std::path::{Path, PathBuf};

/// Result of inspecting the firewall and the two rules for one executable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub firewall_enabled: bool,
    pub inbound: bool,
    pub outbound: bool,
}

impl Status {
    pub fn protected(&self) -> bool {
        self.firewall_enabled && self.inbound && self.outbound
    }

    /// A short Chinese reason suitable for the launch footer.
    pub fn summary(&self) -> String {
        if self.protected() {
            return "防火墙与出入站阻止规则已就绪".to_owned();
        }
        let mut missing = Vec::new();
        if !self.firewall_enabled {
            missing.push("防火墙未全部开启");
        }
        match (self.inbound, self.outbound) {
            (false, false) => missing.push("缺少入站/出站阻止规则"),
            (false, true) => missing.push("缺少入站阻止规则"),
            (true, false) => missing.push("缺少出站阻止规则"),
            (true, true) => {}
        }
        missing.join("，")
    }

    /// Label for the single one-click repair button.
    pub fn repair_label(&self) -> &'static str {
        match (self.firewall_enabled, self.inbound, self.outbound) {
            (true, true, true) => "防护已启用",
            (false, _, _) if !self.inbound || !self.outbound => "一键启用防护",
            (false, true, true) => "一键开启防火墙",
            (true, false, _) | (true, _, false) => "一键添加阻止规则",
            _ => "一键启用防护",
        }
    }
}

/// Firewall enforcement only exists on Windows. Other platforms report a
/// protected status so the launcher code remains platform-neutral.
pub fn supported() -> bool {
    cfg!(windows)
}

/// Deterministic display names for a per-executable firewall rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleNames {
    pub inbound: String,
    pub outbound: String,
}

pub fn rule_names(executable: &Path) -> RuleNames {
    let key = executable.to_string_lossy().to_ascii_lowercase();
    let hash = fnv1a(&key);
    RuleNames {
        inbound: format!("Vic Block Inbound {hash:016x}"),
        outbound: format!("Vic Block Outbound {hash:016x}"),
    }
}

fn fnv1a(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The executable path used in firewall comparisons. Do not canonicalize:
/// Windows stores the path exactly as it was provided and `\\?\` prefixes
/// would make the rule mismatch.
pub fn normalized_executable(executable: &Path) -> PathBuf {
    if executable.is_absolute() {
        executable.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|dir| dir.join(executable))
            .unwrap_or_else(|_| executable.to_path_buf())
    }
}

#[cfg(not(windows))]
pub fn check(_executable: &Path) -> Result<Status, String> {
    Ok(Status {
        firewall_enabled: true,
        inbound: true,
        outbound: true,
    })
}

#[cfg(not(windows))]
pub fn repair(_executable: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn check(executable: &Path) -> Result<Status, String> {
    platform::check(&normalized_executable(executable))
}

#[cfg(windows)]
pub fn repair(executable: &Path) -> Result<(), String> {
    platform::repair(&normalized_executable(executable))
}

#[cfg(windows)]
mod platform {
    use std::{
        io::Read,
        os::windows::process::CommandExt,
        path::Path,
        process::{Command, Output, Stdio},
        thread,
        time::{Duration, Instant},
    };

    use serde::Deserialize;

    use super::{rule_names, Status};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CHECK_TIMEOUT: Duration = Duration::from_secs(25);
    const REPAIR_TIMEOUT: Duration = Duration::from_secs(180);

    #[derive(Deserialize)]
    struct CheckOutput {
        #[serde(default)]
        error: String,
        #[serde(default)]
        firewall_enabled: bool,
        #[serde(default)]
        inbound: bool,
        #[serde(default)]
        outbound: bool,
    }

    pub fn check(executable: &Path) -> Result<Status, String> {
        let names = rule_names(executable);
        let script = r#"
$ErrorActionPreference = 'Stop'
try {
    $exe = $env:VIC_FW_EXE
    $profiles = @(Get-NetFirewallProfile -ErrorAction Stop)
    $enabled = $profiles.Count -gt 0
    foreach ($profile in $profiles) {
        if (-not [bool]$profile.Enabled) { $enabled = $false }
    }

    $inbound = $false
    $outbound = $false
    $ruleSets = @(
        @{ Name = $env:VIC_FW_IN; Direction = 'Inbound'; Result = 'inbound' },
        @{ Name = $env:VIC_FW_OUT; Direction = 'Outbound'; Result = 'outbound' }
    )
    foreach ($set in $ruleSets) {
        foreach ($rule in @(Get-NetFirewallRule -DisplayName $set.Name -ErrorAction SilentlyContinue)) {
            if (-not [bool]$rule.Enabled) { continue }
            if ($rule.Direction.ToString() -ne $set.Direction) { continue }
            if ($rule.Action.ToString() -ne 'Block') { continue }
            foreach ($filter in @($rule | Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue)) {
                if ($filter.Program -ieq $exe) {
                    if ($set.Result -eq 'inbound') { $inbound = $true } else { $outbound = $true }
                }
            }
        }
    }

    [pscustomobject]@{
        error = ''
        firewall_enabled = [bool]$enabled
        inbound = [bool]$inbound
        outbound = [bool]$outbound
    } | ConvertTo-Json -Compress
} catch {
    [pscustomobject]@{ error = $_.Exception.Message } | ConvertTo-Json -Compress
    exit 1
}
"#;
        let env = [
            ("VIC_FW_EXE", executable.to_string_lossy().into_owned()),
            ("VIC_FW_IN", names.inbound),
            ("VIC_FW_OUT", names.outbound),
        ];
        let output = run_powershell(script, &env, CHECK_TIMEOUT)?;
        let raw = String::from_utf8_lossy(&output.stdout);
        let line = raw
            .lines()
            .rev()
            .find(|line| line.trim_start().starts_with('{'))
            .ok_or_else(|| format!("防火墙检查没有返回结果：{}", output_text(&output)))?;
        let parsed: CheckOutput = serde_json::from_str(line)
            .map_err(|error| format!("防火墙检查结果无法解析：{error}"))?;
        if !parsed.error.trim().is_empty() {
            return Err(format!("防火墙检查失败：{}", parsed.error.trim()));
        }
        if !output.status.success() {
            return Err(format!("防火墙检查失败：{}", output_text(&output)));
        }
        Ok(Status {
            firewall_enabled: parsed.firewall_enabled,
            inbound: parsed.inbound,
            outbound: parsed.outbound,
        })
    }

    pub fn repair(executable: &Path) -> Result<(), String> {
        let names = rule_names(executable);
        let script = r#"
$ErrorActionPreference = 'Stop'
$exe = $env:VIC_FW_EXE
try {
    Set-Service -Name MpsSvc -StartupType Automatic -ErrorAction SilentlyContinue
    Start-Service -Name MpsSvc -ErrorAction Stop
    Set-NetFirewallProfile -Profile Domain,Private,Public -Enabled True -ErrorAction Stop

    $rules = @(
        @{ Name = $env:VIC_FW_IN; Direction = 'Inbound' },
        @{ Name = $env:VIC_FW_OUT; Direction = 'Outbound' }
    )
    foreach ($rule in $rules) {
        Get-NetFirewallRule -DisplayName $rule.Name -ErrorAction SilentlyContinue |
            Remove-NetFirewallRule -ErrorAction SilentlyContinue
        New-NetFirewallRule -DisplayName $rule.Name -Direction $rule.Direction -Program $exe -Action Block -Profile Any -Enabled True -Group 'Vic Launcher' -Description 'Vic firewall protection for the active Victory build' -ErrorAction Stop | Out-Null
    }
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;
        let env = [
            ("VIC_FW_EXE", executable.to_string_lossy().into_owned()),
            ("VIC_FW_IN", names.inbound),
            ("VIC_FW_OUT", names.outbound),
        ];
        let output = elevated_powershell(script, &env, REPAIR_TIMEOUT)?;
        if output.status.success() {
            return Ok(());
        }
        let detail = output_text(&output);
        if detail.to_ascii_lowercase().contains("canceled")
            || detail.to_ascii_lowercase().contains("cancelled")
            || detail.contains("取消")
        {
            return Err("管理员权限请求已取消，防火墙保护未启用".to_owned());
        }
        Err(format!("启用防火墙或添加阻止规则失败：{detail}"))
    }

    fn elevated_powershell(
        inner_script: &str,
        env: &[(&str, String)],
        timeout: Duration,
    ) -> Result<Output, String> {
        let encoded = encode_utf16le_base64(inner_script);
        let launcher = format!(
            r#"
$ErrorActionPreference = 'Stop'
try {{
    $arguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', '{encoded}')
    $process = Start-Process -FilePath 'powershell.exe' -ArgumentList $arguments -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    exit $process.ExitCode
}} catch {{
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}}
"#
        );
        run_powershell(&launcher, env, timeout)
    }

    fn run_powershell(
        script: &str,
        env: &[(&str, String)],
        timeout: Duration,
    ) -> Result<Output, String> {
        let mut command = Command::new("powershell.exe");
        command
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        for (key, value) in env {
            command.env(key, value);
        }

        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动 Windows 防火墙检查：{error}"))?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    return child
                        .wait_with_output()
                        .map_err(|error| format!("读取防火墙检查结果失败：{error}"));
                }
                Ok(None) if started.elapsed() >= timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("防火墙操作超时，请重试".to_owned());
                }
                Ok(None) => thread::sleep(Duration::from_millis(60)),
                Err(error) => return Err(format!("等待防火墙操作失败：{error}")),
            }
        }
    }

    fn output_text(output: &Output) -> String {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !stderr.is_empty() {
            return stderr;
        }
        let mut stdout = String::new();
        let mut reader = &output.stdout[..];
        let _ = reader.read_to_string(&mut stdout);
        stdout.trim().to_owned()
    }

    fn encode_utf16le_base64(value: &str) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes: Vec<u8> = value
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((triple >> 6) & 0x3f) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(triple & 0x3f) as usize] as char
            } else {
                '='
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_requires_all_three_signals() {
        let ready = Status {
            firewall_enabled: true,
            inbound: true,
            outbound: true,
        };
        assert!(ready.protected());
        assert_eq!(ready.repair_label(), "防护已启用");
        assert!(!Status {
            firewall_enabled: false,
            inbound: true,
            outbound: true,
        }
        .protected());
        assert_eq!(
            Status {
                firewall_enabled: true,
                inbound: false,
                outbound: true,
            }
            .repair_label(),
            "一键添加阻止规则"
        );
    }

    #[cfg(windows)]
    #[test]
    fn reads_firewall_status_with_powershell() {
        let status = check(Path::new("C:\\Windows\\System32\\notepad.exe"))
            .expect("Windows firewall status should be readable");
        assert!(
            status.firewall_enabled,
            "host firewall profiles should be enabled"
        );
    }

    #[test]
    fn rule_names_are_stable_and_path_scoped() {
        let a = rule_names(Path::new(
            "C:\\Vic\\packages\\TrustNo1-Coder_Darner\\game.exe",
        ));
        let b = rule_names(Path::new(
            "c:\\vic\\packages\\trustno1-coder_darner\\GAME.EXE",
        ));
        assert_eq!(a, b);
        assert!(a.inbound.starts_with("Vic Block Inbound "));
        assert!(a.outbound.starts_with("Vic Block Outbound "));

        let other = rule_names(Path::new("C:\\Vic\\packages\\Other\\game.exe"));
        assert_ne!(a.inbound, other.inbound);
    }
}
