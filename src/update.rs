//! Real launcher update support: resolve the latest release manifest, download
//! the platform binary through the mirror, verify it and hand installation to a
//! small detached helper so the running executable can be replaced.

use std::{
    collections::BTreeMap,
    env, fmt,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::packages::Package;

/// Build metadata injected by the release workflow. Local builds fall back to
/// the Cargo package version.
pub const CURRENT_VERSION: &str = match option_env!("VIC_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

const STABLE_LAUNCHER_URL: &str = "https://gh-proxy.org/https://github.com/Shaun-Fong/GETAI/releases/download/launcher-info-stable/launcher.json";
const DEV_LAUNCHER_URL: &str = "https://gh-proxy.org/https://github.com/Shaun-Fong/GETAI/releases/download/launcher-info-dev/launcher.json";
const STABLE_PACKAGES_URL: &str = "https://gh-proxy.org/https://github.com/Shaun-Fong/GETAI/releases/download/packages-info-stable/packages.json";
const DEV_PACKAGES_URL: &str = "https://gh-proxy.org/https://github.com/Shaun-Fong/GETAI/releases/download/packages-info-dev/packages.json";
const RELEASE_PREFIX: &str = "https://github.com/Shaun-Fong/GETAI/releases/download/";
const PROXY_PREFIX: &str = "https://gh-proxy.org/";
const USER_AGENT: &str = concat!("Vic-Updater/", env!("CARGO_PKG_VERSION"));
const INFO_SCHEMA: u32 = 2;

pub fn user_agent() -> &'static str {
    USER_AGENT
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Dev,
}

impl Channel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Dev => "dev",
        }
    }

    pub fn is_dev(self) -> bool {
        self == Self::Dev
    }

    /// `-dev` explicitly selects the development channel. A launcher built
    /// with a `-dev` version suffix always stays on the development channel,
    /// even when the flag is omitted.
    pub fn detect() -> Self {
        let flag = env::args()
            .skip(1)
            .any(|arg| arg == "-dev" || arg == "--dev");
        if flag || CURRENT_VERSION.contains("-dev") {
            Self::Dev
        } else {
            Self::Stable
        }
    }

    fn launcher_url(self) -> &'static str {
        match self {
            Self::Stable => STABLE_LAUNCHER_URL,
            Self::Dev => DEV_LAUNCHER_URL,
        }
    }

    fn packages_url(self) -> &'static str {
        match self {
            Self::Stable => STABLE_PACKAGES_URL,
            Self::Dev => DEV_PACKAGES_URL,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Version {
    parts: Vec<u64>,
    pre: Vec<String>,
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Version {}

impl Version {
    pub fn parse(input: &str) -> Result<Self, String> {
        let input = input.trim();
        let input = input.strip_prefix('v').unwrap_or(input).trim();
        if input.is_empty() {
            return Err("版本号为空".to_owned());
        }

        let (core, pre) = match input.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (input, None),
        };
        let mut parts = Vec::new();
        for part in core.split('.') {
            if part.is_empty() {
                return Err(format!("版本号格式无效：{input}"));
            }
            let value = part
                .parse::<u64>()
                .map_err(|_| format!("版本号格式无效：{input}"))?;
            parts.push(value);
        }

        let mut pre_parts = Vec::new();
        if let Some(pre) = pre {
            if pre.is_empty() {
                return Err(format!("版本号格式无效：{input}"));
            }
            for part in pre.split('.') {
                if part.is_empty()
                    || !part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    return Err(format!("版本号格式无效：{input}"));
                }
                pre_parts.push(part.to_owned());
            }
            if pre_parts.first().map(String::as_str) != Some("dev") {
                return Err(format!("版本号格式无效：{input}"));
            }
        }

        Ok(Self {
            parts,
            pre: pre_parts,
        })
    }

    pub fn current() -> Self {
        Self::parse(CURRENT_VERSION).unwrap_or_else(|_| Self {
            parts: vec![0],
            pre: vec![],
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = self
            .parts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".");
        f.write_str(&text)?;
        if !self.pre.is_empty() {
            f.write_str("-")?;
            f.write_str(&self.pre.join("."))?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let length = self.parts.len().max(other.parts.len());
        for index in 0..length {
            let left = self.parts.get(index).copied().unwrap_or(0);
            let right = other.parts.get(index).copied().unwrap_or(0);
            match left.cmp(&right) {
                std::cmp::Ordering::Equal => {}
                ordering => return ordering,
            }
        }

        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (false, false) => compare_prerelease(&self.pre, &other.pre),
        }
    }
}

fn compare_prerelease(left: &[String], right: &[String]) -> std::cmp::Ordering {
    let length = left.len().max(right.len());
    for index in 0..length {
        match (left.get(index), right.get(index)) {
            (Some(left), Some(right)) => {
                let ordering = match (left.parse::<u64>(), right.parse::<u64>()) {
                    (Ok(left), Ok(right)) => left.cmp(&right),
                    _ => left.cmp(right),
                };
                if ordering != std::cmp::Ordering::Equal {
                    return ordering;
                }
            }
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => break,
        }
    }
    std::cmp::Ordering::Equal
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub platform: &'static str,
    pub url: String,
    pub proxied_url: String,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug)]
pub enum CheckOutcome {
    /// The repository has no release with an `info.json` asset yet.
    NoRelease,
    UpToDate,
    Available(Release),
}

/// The result of one manifest check. The announcement and package catalogue
/// are independent of whether a launcher update is available.
#[derive(Debug)]
pub struct CheckResult {
    pub outcome: CheckOutcome,
    pub announcement: Option<String>,
    pub packages: Vec<Package>,
    pub channel: Channel,
}

#[derive(Deserialize)]
struct InfoFile {
    schema: u32,
    #[serde(default)]
    channel: String,
    launcher: LauncherInfo,
    #[serde(default)]
    announcement: String,
    #[serde(default)]
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct PackagesFile {
    schema: u32,
    #[serde(default)]
    channel: String,
    #[serde(default)]
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct LauncherInfo {
    version: String,
    files: BTreeMap<String, DownloadEntry>,
}

#[derive(Deserialize)]
struct DownloadEntry {
    url: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

fn fetch_text(url: &str, allow_404: bool) -> Result<Option<String>, String> {
    let agent = http_agent(Duration::from_secs(30));
    let mut response = match agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Cache-Control", "no-cache")
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) if allow_404 => return Ok(None),
        Err(error) => return Err(format!("获取更新信息失败：{error}")),
    };
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("读取更新信息失败：{error}"))?;
    Ok(Some(body))
}

pub fn check_latest(channel: Channel) -> Result<CheckResult, String> {
    let current = Version::parse(CURRENT_VERSION)
        .map_err(|error| format!("当前启动器版本号无效：{error}"))?;
    let launcher_url = format!("{}?t={}", channel.launcher_url(), now_millis());
    let Some(launcher_body) = fetch_text(&launcher_url, true)? else {
        return Ok(CheckResult {
            outcome: CheckOutcome::NoRelease,
            announcement: None,
            packages: Vec::new(),
            channel,
        });
    };
    let mut result = parse_latest(&launcher_body, &current, channel)?;

    let packages_url = format!("{}?t={}", channel.packages_url(), now_millis());
    let Some(packages_body) = fetch_text(&packages_url, false)? else {
        return Err("构建包清单不存在".to_owned());
    };
    result.packages = parse_packages(&packages_body, channel)?;
    Ok(result)
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

fn parse_packages(body: &str, channel: Channel) -> Result<Vec<Package>, String> {
    let info: PackagesFile =
        serde_json::from_str(body).map_err(|error| format!("构建包清单格式错误：{error}"))?;
    if info.schema != INFO_SCHEMA {
        return Err(format!(
            "构建包清单版本不受支持：{}（需要 {}）",
            info.schema, INFO_SCHEMA
        ));
    }
    if !info.channel.is_empty() && info.channel != channel.label() {
        return Err(format!(
            "构建包频道不匹配：期望 {}，实际 {}",
            channel.label(),
            info.channel
        ));
    }
    for package in &info.packages {
        validate_package(package)?;
    }
    Ok(info.packages)
}

fn parse_latest(body: &str, current: &Version, channel: Channel) -> Result<CheckResult, String> {
    let info: InfoFile =
        serde_json::from_str(body).map_err(|error| format!("更新信息格式错误：{error}"))?;

    if info.schema != INFO_SCHEMA {
        return Err(format!(
            "更新信息版本不受支持：{}（需要 {}）",
            info.schema, INFO_SCHEMA
        ));
    }

    if !info.channel.is_empty() && info.channel != channel.label() {
        return Err(format!(
            "更新频道不匹配：期望 {}，实际 {}",
            channel.label(),
            info.channel
        ));
    }

    for package in &info.packages {
        validate_package(package)?;
    }

    let announcement = normalize_announcement(&info.announcement);
    let latest = Version::parse(&info.launcher.version)
        .map_err(|error| format!("更新信息中的版本号无效：{error}"))?;
    if latest <= *current {
        return Ok(CheckResult {
            outcome: CheckOutcome::UpToDate,
            announcement,
            packages: info.packages,
            channel,
        });
    }

    let platform = platform_key().ok_or_else(|| "当前系统或架构暂不支持自动更新".to_owned())?;
    let entry = info
        .launcher
        .files
        .get(platform)
        .ok_or_else(|| format!("这个版本没有提供当前平台（{platform}）的启动器更新包"))?;

    let url = entry.url.trim().to_owned();
    validate_release_url(&url)?;

    let sha256 = entry
        .sha256
        .as_ref()
        .map(|value| value.trim().to_ascii_lowercase());
    if let Some(sum) = &sha256 {
        if sum.len() != 64 || !sum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("更新信息中的 SHA-256 校验值无效".to_owned());
        }
    }

    Ok(CheckResult {
        outcome: CheckOutcome::Available(Release {
            version: latest,
            platform,
            proxied_url: proxy_url(&url),
            url,
            sha256,
            size: entry.size,
        }),
        announcement,
        packages: info.packages,
        channel,
    })
}

fn validate_package(package: &Package) -> Result<(), String> {
    if package.id.trim().is_empty() {
        return Err("构建包缺少 id".to_owned());
    }
    if !package.is_windows_package() {
        return Ok(());
    }
    if package.asset.url.trim().is_empty() {
        return Err(format!("构建包 {} 缺少下载地址", package.id));
    }
    validate_release_url(package.asset.url.trim())?;
    if let Some(sum) = &package.asset.sha256 {
        let sum = sum.trim();
        if sum.len() != 64 || !sum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("构建包 {} 的 SHA-256 无效", package.id));
        }
    } else {
        return Err(format!("构建包 {} 缺少 SHA-256 校验值", package.id));
    }
    if package.asset.size.unwrap_or(0) == 0 {
        return Err(format!("构建包 {} 缺少文件大小", package.id));
    }
    if package.launch.executable.trim().is_empty()
        || package.launch.executable.contains('/')
        || package.launch.executable.contains('\\')
    {
        return Err(format!("构建包 {} 的可执行文件名无效", package.id));
    }
    validate_launch(&package.launch)?;
    Ok(())
}

fn validate_launch(launch: &crate::packages::LaunchManifest) -> Result<(), String> {
    use crate::packages::{ParamApply, ParamControl};

    let mut seen = std::collections::HashSet::new();
    for parameter in &launch.parameters {
        if parameter.id.trim().is_empty() || !seen.insert(parameter.id.clone()) {
            return Err(format!("启动参数 id 缺失或重复：{}", parameter.id));
        }
        match &parameter.control {
            ParamControl::Select { default, choices } => {
                if choices.is_empty() || !choices.iter().any(|choice| choice.value == *default) {
                    return Err(format!("启动参数 {} 的默认选项无效", parameter.id));
                }
            }
            ParamControl::Number {
                default,
                min,
                max,
                step,
            } => {
                if *min > *max || *step <= 0 || *default < *min || *default > *max {
                    return Err(format!("启动参数 {} 的数值范围无效", parameter.id));
                }
            }
            ParamControl::Toggle { .. } => {}
            ParamControl::Decimal {
                default,
                min,
                max,
                step,
            } => {
                if !min.is_finite()
                    || !max.is_finite()
                    || !step.is_finite()
                    || *min > *max
                    || *step <= 0.0
                    || *default < *min
                    || *default > *max
                {
                    return Err(format!("启动参数 {} 的小数范围无效", parameter.id));
                }
            }
        }
        if let ParamApply::Flag { arg, when } = &parameter.apply {
            if arg.trim().is_empty() || when.is_empty() {
                return Err(format!("启动参数 {} 的 flag 配置无效", parameter.id));
            }
        }
        if let ParamApply::Value { arg, .. } = &parameter.apply {
            if arg.trim().is_empty() {
                return Err(format!("启动参数 {} 的 value 配置无效", parameter.id));
            }
        }
        if let ParamApply::Set { name } = &parameter.apply {
            let known_prefix = ["VICTORY_", "DARNER_", "LEONIDA_"]
                .iter()
                .any(|prefix| name.starts_with(prefix));
            let valid = known_prefix
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
            if !valid {
                return Err(format!("启动参数 {} 的 --set 名称无效", parameter.id));
            }
        }
    }
    Ok(())
}

fn normalize_announcement(raw: &str) -> Option<String> {
    let text = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .trim_start_matches('\u{feff}')
        .trim()
        .to_owned();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn platform_key() -> Option<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("macos", "aarch64") => Some("macos-aarch64"),
        ("macos", "x86_64") => Some("macos-x86_64"),
        _ => None,
    }
}

pub fn proxy_url(url: &str) -> String {
    if url.starts_with(PROXY_PREFIX) {
        url.to_owned()
    } else {
        format!("{PROXY_PREFIX}{url}")
    }
}

fn validate_release_url(url: &str) -> Result<(), String> {
    if url.starts_with(RELEASE_PREFIX) {
        Ok(())
    } else {
        Err("更新信息包含了非 Vic Release 地址，已拒绝".to_owned())
    }
}

fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// Downloads `release` into the system temporary directory. The progress
/// callback receives fractions in `0.0..=1.0`.
pub fn download(
    release: &Release,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消更新".to_owned());
    }

    let dir = env::temp_dir().join("vic-update");
    fs::create_dir_all(&dir).map_err(|error| format!("无法创建更新临时目录：{error}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let suffix = if cfg!(target_os = "windows") {
        ".exe"
    } else {
        ""
    };
    let path = dir.join(format!("Vic-{}-{stamp}{suffix}", release.version));

    let agent = http_agent(Duration::from_secs(900));
    let response = agent
        .get(&release.proxied_url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(404) => "更新包不存在（404）".to_owned(),
            ureq::Error::StatusCode(status) => format!("更新包下载失败：HTTP {status}"),
            other => format!("更新包下载失败：{other}"),
        })?;

    let body = response.into_body();
    let total = body.content_length().or(release.size);
    let mut reader = body.into_reader();
    let mut file = File::create(&path)
        .map_err(|error| format!("无法写入更新临时文件 {}：{error}", path.display()))?;

    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut downloaded = 0_u64;
    let mut last_percent = 255_u8;
    progress(0.0);

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            cleanup(&path);
            return Err("已取消更新".to_owned());
        }

        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(error) => {
                drop(file);
                cleanup(&path);
                return Err(format!("读取更新包失败：{error}"));
            }
        };
        if count == 0 {
            break;
        }

        if let Err(error) = file.write_all(&buffer[..count]) {
            drop(file);
            cleanup(&path);
            return Err(format!("写入更新包失败：{error}"));
        }
        hasher.update(&buffer[..count]);
        downloaded += count as u64;

        if let Some(total) = total.filter(|total| *total > 0) {
            let fraction = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
            let percent = (fraction * 100.0).floor().clamp(0.0, 100.0) as u8;
            if percent != last_percent {
                last_percent = percent;
                progress(fraction);
            }
        }
    }

    if let Some(expected) = release.size {
        if downloaded != expected {
            drop(file);
            cleanup(&path);
            return Err(format!(
                "更新包大小不一致：期望 {expected} 字节，实际 {downloaded} 字节"
            ));
        }
    }

    drop(file);
    if let Some(expected) = &release.sha256 {
        let actual = format!("{:x}", hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            cleanup(&path);
            return Err("更新包校验失败：SHA-256 不一致".to_owned());
        }
    }

    if !valid_binary_magic(&path) {
        cleanup(&path);
        return Err("下载的更新包不是当前系统的可执行文件".to_owned());
    }

    progress(1.0);
    Ok(path)
}

/// Spawns a detached helper that waits for this process to exit, replaces the
/// running executable, and starts the new version.
pub fn install_and_restart(downloaded: &Path) -> Result<(), String> {
    if !downloaded.is_file() {
        return Err("更新文件不存在，无法安装".to_owned());
    }

    let target =
        env::current_exe().map_err(|error| format!("无法定位当前启动器可执行文件：{error}"))?;
    ensure_target_writable(&target)?;

    #[cfg(target_os = "windows")]
    spawn_windows_installer(downloaded, &target)?;

    #[cfg(unix)]
    spawn_unix_installer(downloaded, &target)?;

    #[cfg(not(any(target_os = "windows", unix)))]
    {
        let _ = downloaded;
        let _ = target;
        return Err("当前系统暂不支持自动安装更新".to_owned());
    }

    Ok(())
}

fn ensure_target_writable(target: &Path) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "无法定位启动器所在目录".to_owned())?;
    let probe = parent.join(format!(".vic-write-test-{}", std::process::id()));
    match File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(format!(
            "没有权限写入启动器所在目录 {}：{error}",
            parent.display()
        )),
    }
}

fn cleanup(path: &Path) {
    let _ = fs::remove_file(path);
}

fn valid_binary_magic(path: &Path) -> bool {
    let mut magic = [0_u8; 4];
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if file.read_exact(&mut magic).is_err() {
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        magic[..2] == *b"MZ"
    }

    #[cfg(target_os = "linux")]
    {
        magic == *b"\x7fELF"
    }

    #[cfg(target_os = "macos")]
    {
        matches!(
            magic,
            [0xcf, 0xfa, 0xed, 0xfe]
                | [0xce, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xfe, 0xed, 0xfa, 0xce]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
        )
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn spawn_windows_installer(downloaded: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let parent_id = std::process::id();
    let script_path = env::temp_dir().join(format!("vic-update-{parent_id}.ps1"));
    let log_path = env::temp_dir().join(format!("vic-update-{parent_id}.log"));
    let new_path = target.with_extension("exe.new");
    let backup_path = target.with_extension("exe.old");

    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$parentId = {parent_id}
$source = {source}
$target = {target}
$newPath = {new_path}
$backup = {backup}
$log = {log}

function Write-Log([string] $message) {{
    Add-Content -LiteralPath $log -Value ('[' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + '] ' + $message) -Encoding UTF8
}}

try {{
    Write-Log 'update helper started'
    $parent = Get-Process -Id $parentId -ErrorAction SilentlyContinue
    if ($null -ne $parent) {{
        [void] $parent.WaitForExit(120000)
    }}

    Copy-Item -LiteralPath $source -Destination $newPath -Force
    Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $target) {{
        Copy-Item -LiteralPath $target -Destination $backup -Force
    }}
    Move-Item -LiteralPath $newPath -Destination $target -Force
    Start-Process -FilePath $target -WorkingDirectory (Split-Path -Parent $target)
    Write-Log 'updated and restarted'
}} catch {{
    Write-Log ('failed: ' + $_.Exception.Message)
    if (Test-Path -LiteralPath $backup) {{
        try {{
            Copy-Item -LiteralPath $backup -Destination $target -Force
            Start-Process -FilePath $target -WorkingDirectory (Split-Path -Parent $target)
        }} catch {{
            Write-Log ('restore failed: ' + $_.Exception.Message)
        }}
    }}
    exit 1
}} finally {{
    Remove-Item -LiteralPath $source -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}}
"#,
        parent_id = parent_id,
        source = ps_literal(downloaded),
        target = ps_literal(target),
        new_path = ps_literal(&new_path),
        backup = ps_literal(&backup_path),
        log = ps_literal(&log_path),
    );
    // Windows PowerShell 5.1 needs a UTF-8 BOM to read non-ASCII paths in a
    // script file correctly.
    let script = format!("\u{feff}{script}");

    fs::write(&script_path, script).map_err(|error| format!("无法写入更新安装脚本：{error}"))?;

    let mut command = std::process::Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW);
    command
        .spawn()
        .map_err(|error| format!("无法启动更新安装器：{error}"))?;

    Ok(())
}

#[cfg(target_os = "windows")]
fn ps_literal(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

#[cfg(unix)]
fn spawn_unix_installer(downloaded: &Path, target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let parent_id = std::process::id();
    let script_path = env::temp_dir().join(format!("vic-update-{parent_id}.sh"));
    let new_path = target.with_extension("vic-new");

    let script = format!(
        "#!/bin/sh\n\
         set -eu\n\
         i=0\n\
         while kill -0 {parent_id} 2>/dev/null; do\n\
           i=$((i+1))\n\
           [ \"$i\" -gt 600 ] && exit 1\n\
           sleep 0.2\n\
         done\n\
         cp -- {source} {new_path}\n\
         chmod +x {new_path}\n\
         mv -f -- {new_path} {target}\n\
         nohup {target} >/dev/null 2>&1 &\n\
         rm -f -- {script}\n",
        parent_id = parent_id,
        source = sh_quote(downloaded),
        new_path = sh_quote(&new_path),
        target = sh_quote(target),
        script = sh_quote(&script_path),
    );

    fs::write(&script_path, script).map_err(|error| format!("无法写入更新安装脚本：{error}"))?;
    let mut permissions = fs::metadata(&script_path)
        .map_err(|error| format!("无法读取更新安装脚本权限：{error}"))?
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&script_path, permissions)
        .map_err(|error| format!("无法设置更新安装脚本权限：{error}"))?;

    std::process::Command::new("/bin/sh")
        .arg(&script_path)
        .spawn()
        .map_err(|error| format!("无法启动更新安装器：{error}"))?;

    Ok(())
}

#[cfg(unix)]
fn sh_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current(version: &str) -> Version {
        Version::parse(version).expect("test version should parse")
    }

    #[test]
    fn versions_parse_and_compare_numerically() {
        assert_eq!(
            Version::parse("v2026.12.1.10").unwrap().to_string(),
            "2026.12.1.10"
        );
        assert!(current("2026.12.1.10") > current("2026.12.1.9"));
        assert!(current("2026.12.2.0") > current("2026.12.1.99"));
        assert_eq!(current("1.0"), current("1.0.0"));
        assert_eq!(current("2").parts, vec![2]);
        assert!(current("2026.12.1.0") > current("2026.12.1.0-dev.1"));
        assert!(current("2026.12.1.0-dev.2") > current("2026.12.1.0-dev.1"));
        assert_eq!(
            Version::parse("2026.12.1.0-dev.1").unwrap().to_string(),
            "2026.12.1.0-dev.1"
        );
    }

    #[test]
    fn invalid_versions_are_rejected() {
        assert!(Version::parse("").is_err());
        assert!(Version::parse("2026..1").is_err());
        assert!(Version::parse("2026.12-beta").is_err());
    }

    #[test]
    fn proxy_url_is_added_only_once() {
        let url = "https://github.com/Shaun-Fong/GETAI/releases/download/v1/vic.exe";
        let proxied = proxy_url(url);
        assert_eq!(proxied, format!("https://gh-proxy.org/{url}"));
        assert_eq!(proxy_url(&proxied), proxied);
    }

    #[test]
    fn parses_available_release_for_this_platform() {
        let platform = platform_key().expect("test platform should be supported");
        let mut files = serde_json::Map::new();
        files.insert(
            platform.to_owned(),
            serde_json::json!({
                "url": "https://github.com/Shaun-Fong/GETAI/releases/download/v2026.12.1.0/vic-test.exe",
                "sha256": "a".repeat(64),
                "size": 42
            }),
        );
        let body = serde_json::json!({
            "schema": 2,
            "announcement": "  本周更新维护公告\n第二行  ",
            "launcher": {
                "version": "2026.12.1.0",
                "files": files
            },
            "packages": []
        })
        .to_string();

        let result = parse_latest(&body, &current("1.0.0"), Channel::Stable).unwrap();
        let CheckResult {
            outcome,
            announcement,
            ..
        } = result;
        let CheckOutcome::Available(release) = outcome else {
            panic!("expected an available release");
        };

        assert_eq!(release.version.to_string(), "2026.12.1.0");
        assert_eq!(release.platform, platform);
        assert_eq!(release.size, Some(42));
        assert!(release.proxied_url.starts_with(PROXY_PREFIX));
        assert_eq!(announcement.as_deref(), Some("本周更新维护公告\n第二行"));
    }

    #[test]
    fn current_or_older_release_is_up_to_date() {
        let platform = platform_key().expect("test platform should be supported");
        let mut files = serde_json::Map::new();
        files.insert(
            platform.to_owned(),
            serde_json::json!({
                "url": "https://github.com/Shaun-Fong/GETAI/releases/download/v1.0.0/vic-test.exe"
            }),
        );
        let body = serde_json::json!({
            "schema": 2,
            "launcher": {
                "version": "1.0.0",
                "files": files
            },
            "packages": []
        })
        .to_string();

        let result = parse_latest(&body, &current("1.0.0"), Channel::Stable).unwrap();
        assert!(matches!(result.outcome, CheckOutcome::UpToDate));
        assert_eq!(result.announcement, None);
    }

    #[test]
    fn announcement_is_optional_and_empty_values_are_ignored() {
        let platform = platform_key().expect("test platform should be supported");
        let mut files = serde_json::Map::new();
        files.insert(
            platform.to_owned(),
            serde_json::json!({
                "url": "https://github.com/Shaun-Fong/GETAI/releases/download/v1.0.0/vic-test.exe"
            }),
        );

        for announcement in [
            serde_json::Value::Null,
            serde_json::json!(""),
            serde_json::json!("  \n "),
        ] {
            let mut body = serde_json::json!({
                "schema": 2,
                "launcher": {
                    "version": "1.0.0",
                    "files": files.clone()
                },
                "packages": []
            });
            if !announcement.is_null() {
                body["announcement"] = announcement;
            }
            let result =
                parse_latest(&body.to_string(), &current("1.0.0"), Channel::Stable).unwrap();
            assert_eq!(result.announcement, None);
        }
    }

    #[test]
    fn rejects_download_urls_outside_vic_releases() {
        assert!(validate_release_url("https://example.com/vic.exe").is_err());
        assert!(validate_release_url(RELEASE_PREFIX).is_ok());
    }
}
