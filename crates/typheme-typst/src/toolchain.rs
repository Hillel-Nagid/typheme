use std::cmp::Reverse;
use std::env;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use reqwest::blocking::Client;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolchainSource {
    Explicit,
    Managed,
    Path,
    CommonLocation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypstToolchain {
    pub executable: PathBuf,
    pub version: String,
    pub source: ToolchainSource,
}

#[derive(Debug, Clone)]
pub struct DiscoveryOptions {
    pub explicit: Option<PathBuf>,
    pub managed_root: PathBuf,
}

impl Default for DiscoveryOptions {
    fn default() -> Self {
        Self {
            explicit: env::var_os("TYPHEME_TYPST").map(PathBuf::from),
            managed_root: default_managed_root(),
        }
    }
}

pub fn discover(options: &DiscoveryOptions) -> Result<Option<TypstToolchain>, ToolchainError> {
    if let Some(path) = &options.explicit {
        return probe(path, ToolchainSource::Explicit).map(Some);
    }

    for path in managed_candidates(&options.managed_root)? {
        if let Ok(toolchain) = probe(&path, ToolchainSource::Managed) {
            return Ok(Some(toolchain));
        }
    }
    for path in path_candidates() {
        if let Ok(toolchain) = probe(&path, ToolchainSource::Path) {
            return Ok(Some(toolchain));
        }
    }
    for path in common_candidates() {
        if let Ok(toolchain) = probe(&path, ToolchainSource::CommonLocation) {
            return Ok(Some(toolchain));
        }
    }
    Ok(None)
}

pub fn probe(
    executable: impl AsRef<Path>,
    source: ToolchainSource,
) -> Result<TypstToolchain, ToolchainError> {
    let executable = executable.as_ref();
    let output = Command::new(executable)
        .arg("--version")
        .output()
        .map_err(|error| ToolchainError::Probe(executable.to_path_buf(), error))?;
    if !output.status.success() {
        return Err(ToolchainError::InvalidVersion(
            executable.to_path_buf(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    let version = parse_typst_version(&String::from_utf8_lossy(&output.stdout))
        .ok_or_else(|| {
            ToolchainError::InvalidVersion(
                executable.to_path_buf(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
            )
        })?
        .to_owned();
    Ok(TypstToolchain {
        executable: executable.to_path_buf(),
        version,
        source,
    })
}

pub fn latest_release_version() -> Result<String, ToolchainError> {
    let mut headers = HeaderMap::new();
    if let Ok(token) = env::var("GITHUB_TOKEN") {
        let value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| ToolchainError::InvalidToken)?;
        headers.insert(AUTHORIZATION, value);
    }
    let client = Client::builder()
        .user_agent("Typheme/0.1")
        .default_headers(headers)
        .build()
        .map_err(ToolchainError::Http)?;
    let release = client
        .get("https://api.github.com/repos/typst/typst/releases/latest")
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::json::<GithubRelease>)
        .map_err(ToolchainError::Http)?;
    Ok(release.tag_name.trim_start_matches('v').to_owned())
}

pub fn install_latest(managed_root: &Path) -> Result<TypstToolchain, ToolchainError> {
    let mut headers = HeaderMap::new();
    if let Ok(token) = env::var("GITHUB_TOKEN") {
        let value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| ToolchainError::InvalidToken)?;
        headers.insert(AUTHORIZATION, value);
    }
    let client = Client::builder()
        .user_agent("Typheme/0.1")
        .default_headers(headers)
        .build()
        .map_err(ToolchainError::Http)?;
    let release_result = client
        .get("https://api.github.com/repos/typst/typst/releases/latest")
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::json::<GithubRelease>);
    let release = match release_result {
        Ok(release) => release,
        Err(error) => {
            let Some(release) = pinned_release_from_env()? else {
                return Err(ToolchainError::Http(error));
            };
            release
        }
    };
    install_release(&client, managed_root, release)
}

fn install_release(
    client: &Client,
    managed_root: &Path,
    release: GithubRelease,
) -> Result<TypstToolchain, ToolchainError> {
    let version = release.tag_name.trim_start_matches('v').to_owned();
    let asset_name = platform_asset_name()?;
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == asset_name)
        .ok_or_else(|| ToolchainError::MissingAsset(asset_name.to_owned()))?;
    let expected = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or_else(|| ToolchainError::MissingDigest(asset.name.clone()))?;
    let archive = client
        .get(&asset.browser_download_url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(ToolchainError::Http)?
        .bytes()
        .map_err(ToolchainError::Http)?;
    let actual = format!("{:x}", Sha256::digest(&archive));
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(ToolchainError::Checksum {
            expected: expected.to_owned(),
            actual,
        });
    }

    fs::create_dir_all(managed_root)?;
    let install_dir = managed_root.join(&version);
    if install_dir.exists() {
        return probe(
            install_dir.join(executable_name()),
            ToolchainSource::Managed,
        );
    }
    let staging = managed_root.join(format!(".installing-{version}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let executable = match extract_executable(&archive, &staging, &asset.name) {
        Ok(path) => path,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    let manifest = PinManifest {
        version: version.clone(),
        asset: asset.name,
        sha256: expected.to_owned(),
        source_url: asset.browser_download_url,
    };
    fs::write(
        staging.join("pin-manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    fs::rename(&staging, &install_dir)?;
    let executable = install_dir.join(
        executable
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new(executable_name())),
    );
    probe(executable, ToolchainSource::Managed)
}

pub fn default_managed_root() -> PathBuf {
    data_root().join("Typheme").join("toolchains")
}

pub fn data_root() -> PathBuf {
    if cfg!(windows) {
        return env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
    }
    if cfg!(target_os = "macos") {
        return home_dir()
            .map(|home| home.join("Library").join("Application Support"))
            .unwrap_or_else(env::temp_dir);
    }
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".local").join("share")))
        .unwrap_or_else(env::temp_dir)
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
}

fn managed_candidates(root: &Path) -> Result<Vec<PathBuf>, ToolchainError> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort_by_key(|path| Reverse(version_key(path)));
    Ok(dirs
        .into_iter()
        .map(|dir| dir.join(executable_name()))
        .collect())
}

pub(crate) fn path_candidates() -> Vec<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["typst.exe", "typst"]
    } else {
        &["typst"]
    };
    env::var_os("PATH")
        .map(|path| {
            env::split_paths(&path)
                .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
                .filter(|path| path.is_file())
                .collect()
        })
        .unwrap_or_default()
}

fn common_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")) {
        paths.push(
            PathBuf::from(home)
                .join(".cargo")
                .join("bin")
                .join(executable_name()),
        );
    }
    if let Some(program_data) = env::var_os("PROGRAMDATA") {
        paths.push(
            PathBuf::from(program_data)
                .join("chocolatey")
                .join("bin")
                .join(executable_name()),
        );
    }
    paths
}

fn parse_typst_version(output: &str) -> Option<&str> {
    let mut words = output.split_whitespace();
    (words.next()? == "typst").then(|| words.next()).flatten()
}

fn version_key(path: &Path) -> Vec<u64> {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

fn executable_name() -> &'static str {
    if cfg!(windows) { "typst.exe" } else { "typst" }
}

fn platform_asset_name() -> Result<&'static str, ToolchainError> {
    match (env::consts::OS, env::consts::ARCH) {
        ("windows", "x86_64") => Ok("typst-x86_64-pc-windows-msvc.zip"),
        ("windows", "aarch64") => Ok("typst-aarch64-pc-windows-msvc.zip"),
        ("linux", "x86_64") => Ok("typst-x86_64-unknown-linux-musl.tar.xz"),
        ("macos", "x86_64") => Ok("typst-x86_64-apple-darwin.tar.xz"),
        ("macos", "aarch64") => Ok("typst-aarch64-apple-darwin.tar.xz"),
        (os, arch) => Err(ToolchainError::UnsupportedPlatform(
            os.to_owned(),
            arch.to_owned(),
        )),
    }
}

fn extract_executable(
    archive: &[u8],
    install_dir: &Path,
    asset_name: &str,
) -> Result<PathBuf, ToolchainError> {
    if asset_name.ends_with(".tar.xz") {
        return extract_tar_xz(archive, install_dir);
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let Some(name) = entry.enclosed_name() else {
            continue;
        };
        if name.file_name().and_then(|value| value.to_str()) != Some("typst.exe") {
            continue;
        }
        let destination = install_dir.join("typst.exe");
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        fs::write(&destination, bytes)?;
        return Ok(destination);
    }
    Err(ToolchainError::MissingExecutable)
}

fn extract_tar_xz(archive: &[u8], install_dir: &Path) -> Result<PathBuf, ToolchainError> {
    let decoder = xz2::read::XzDecoder::new(Cursor::new(archive));
    let mut archive = tar::Archive::new(decoder);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        if path.file_name().and_then(|value| value.to_str()) != Some("typst") {
            continue;
        }
        let destination = install_dir.join("typst");
        entry.unpack(&destination)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&destination)?.permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&destination, permissions)?;
        }
        return Ok(destination);
    }
    Err(ToolchainError::MissingExecutable)
}

fn pinned_release_from_env() -> Result<Option<GithubRelease>, ToolchainError> {
    let Some(version) = env::var("TYPHEME_TYPST_VERSION").ok() else {
        return Ok(None);
    };
    let Some(digest) = env::var("TYPHEME_TYPST_SHA256").ok() else {
        return Err(ToolchainError::MissingPinnedChecksum);
    };
    let asset = platform_asset_name()?.to_owned();
    Ok(Some(GithubRelease {
        tag_name: version.clone(),
        assets: vec![GithubAsset {
            name: asset.clone(),
            browser_download_url: format!(
                "https://github.com/typst/typst/releases/download/v{version}/{asset}"
            ),
            digest: Some(format!("sha256:{digest}")),
        }],
    }))
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PinManifest {
    pub version: String,
    pub asset: String,
    pub sha256: String,
    pub source_url: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ToolchainError {
    #[error("could not probe Typst at {0}: {1}")]
    Probe(PathBuf, std::io::Error),
    #[error("invalid Typst version response from {0}: {1}")]
    InvalidVersion(PathBuf, String),
    #[error("missing release asset {0}")]
    MissingAsset(String),
    #[error("release asset {0} has no SHA-256 digest")]
    MissingDigest(String),
    #[error("release checksum mismatch: expected {expected}, got {actual}")]
    Checksum { expected: String, actual: String },
    #[error("unsupported platform {0}/{1}")]
    UnsupportedPlatform(String, String),
    #[error("only ZIP managed installs are currently supported")]
    UnsupportedArchive,
    #[error("GITHUB_TOKEN contains invalid header characters")]
    InvalidToken,
    #[error("TYPHEME_TYPST_VERSION requires TYPHEME_TYPST_SHA256")]
    MissingPinnedChecksum,
    #[error("Typst archive did not contain its executable")]
    MissingExecutable,
    #[error("could not start Typst sidecar: {0}")]
    Sidecar(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_typst_version() {
        assert_eq!(parse_typst_version("typst 0.14.2 (abc)\n"), Some("0.14.2"));
        assert_eq!(parse_typst_version("other 1.0"), None);
    }

    #[test]
    fn managed_versions_sort_newest_first() {
        let root = env::temp_dir().join(format!("typheme-tools-{}", std::process::id()));
        fs::create_dir_all(root.join("0.9.0")).expect("old dir");
        fs::create_dir_all(root.join("0.15.1")).expect("new dir");
        let candidates = managed_candidates(&root).expect("candidates");
        assert!(candidates[0].starts_with(root.join("0.15.1")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn extracts_typst_from_tar_xz() {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let bytes = b"fake typst";
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "typst-test/typst", &bytes[..])
                .expect("append executable");
            builder.finish().expect("finish tar");
        }
        let mut encoder = xz2::write::XzEncoder::new(Vec::new(), 6);
        encoder.write_all(&tar_bytes).expect("compress");
        let archive = encoder.finish().expect("finish xz");
        let root = env::temp_dir().join(format!("typheme-tar-test-{}", std::process::id()));
        fs::create_dir_all(&root).expect("test root");
        let executable = extract_executable(&archive, &root, "typst-test.tar.xz").expect("extract");
        assert_eq!(
            fs::read(executable).expect("read executable"),
            b"fake typst"
        );
        let _ = fs::remove_dir_all(root);
    }
}
