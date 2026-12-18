//! Update checks against GitHub Releases, and replacing the running program.
//!
//! A release is tagged `vMAJOR.MINOR.PATCH` and carries the program as an
//! asset named [`asset_name`] (e.g. `fondkoll-windows-x86_64.exe`), with its
//! SHA-256 either in a `<asset>.sha256` file or in GitHub's own `digest`
//! field. Without a checksum the release is shown but not installed.
//!
//! Installing writes the new program next to the running one, renames the
//! running one to `<exe>.old` (Windows allows renaming a running program, not
//! overwriting it) and moves the new one into place. The old file is removed
//! at the next start ([`remove_old`]).

use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{DataError, Result};
use crate::http;

/// The public GitHub API.
pub const GITHUB_API: &str = "https://api.github.com";
/// Largest program accepted for download.
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
/// Time allowed for one release download, in place of the client's 60 s:
/// the program is ~20 MB, more than a slow connection fetches in a minute.
const DOWNLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// `MAJOR.MINOR.PATCH` with an optional pre-release (`1.2.0-beta.1`), which
/// sorts before the release itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl FromStr for Version {
    type Err = DataError;

    /// Parses `1.2.3`, `v1.2.3` and `1.2.3-rc.1`; build metadata (`+…`) is ignored.
    fn from_str(s: &str) -> Result<Self> {
        let bad = || DataError::Parse {
            what: "version".into(),
            detail: s.into(),
        };
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split('+').next().unwrap_or(s);
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_owned())),
            Some(_) => return Err(bad()),
            None => (s, None),
        };
        let mut parts = core.split('.').map(|p| p.parse::<u64>().map_err(|_| bad()));
        let (Some(major), Some(minor), Some(patch), None) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad());
        };
        Ok(Version {
            major: major?,
            minor: minor?,
            patch: patch?,
            pre,
        })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => cmp_pre(a, b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Semver pre-release order: dot-separated, numbers numerically and below
/// words, a shorter list first when all shared parts are equal.
fn cmp_pre(a: &str, b: &str) -> Ordering {
    let mut a = a.split('.');
    let mut b = b.split('.');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let o = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(p) = &self.pre {
            write!(f, "-{p}")?;
        }
        Ok(())
    }
}

/// The release asset holding the program for this platform.
pub fn asset_name() -> String {
    format!(
        "fondkoll-{}-{}{}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::consts::EXE_SUFFIX
    )
}

/// A published release.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: Version,
    /// The release page.
    pub url: String,
    /// Release notes (Markdown).
    pub notes: String,
    /// The program for this platform, if the release has one.
    pub asset: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex SHA-256; installing requires it.
    pub sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Debug, Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    /// `sha256:<hex>`, set by GitHub for assets uploaded since 2025.
    #[serde(default)]
    digest: Option<String>,
}

/// Releases of one GitHub repository.
#[derive(Debug, Clone)]
pub struct GitHubReleases {
    client: reqwest::Client,
    api: String,
    repo: String,
    /// Downloads must start with this, so a release can only point at its
    /// own repository's files.
    download_prefix: String,
}

impl GitHubReleases {
    /// `repo` is `owner/name`.
    pub fn new(repo: &str, user_agent: &str) -> Result<Self> {
        Self::with_base(GITHUB_API, "https://github.com", repo, user_agent)
    }

    /// Against other hosts, for tests: `api` serves the API, `web` the downloads.
    pub fn with_base(api: &str, web: &str, repo: &str, user_agent: &str) -> Result<Self> {
        let valid = repo.split('/').count() == 2
            && repo
                .split('/')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
        if !valid {
            return Err(DataError::Parse {
                what: "update repository (owner/name)".into(),
                detail: repo.into(),
            });
        }
        Ok(GitHubReleases {
            client: http::client(user_agent)?,
            api: api.trim_end_matches('/').to_owned(),
            repo: repo.to_owned(),
            download_prefix: format!("{}/{repo}/releases/download/", web.trim_end_matches('/')),
        })
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    /// The latest full release, or `None` if the repository has none.
    pub async fn latest(&self) -> Result<Option<Release>> {
        let url = format!("{}/repos/{}/releases/latest", self.api, self.repo);
        let resp = self
            .client
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(DataError::Status {
                url,
                status: resp.status().as_u16(),
            });
        }
        let raw: RawRelease = resp.json().await?;
        if raw.draft || raw.prerelease {
            return Ok(None);
        }
        let version: Version = raw.tag_name.parse()?;
        let name = asset_name();
        let asset = match raw.assets.iter().find(|a| a.name == name) {
            Some(a) => {
                let from_file = match raw.assets.iter().find(|s| s.name == format!("{name}.sha256")) {
                    Some(s) => self.checksum_file(&s.browser_download_url).await.ok(),
                    None => None,
                };
                let from_digest = a
                    .digest
                    .as_deref()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .and_then(parse_sha256);
                Some(Asset {
                    name: a.name.clone(),
                    url: a.browser_download_url.clone(),
                    size: a.size,
                    sha256: from_file.or(from_digest),
                })
            }
            None => None,
        };
        Ok(Some(Release {
            version,
            url: raw.html_url,
            notes: raw.body.unwrap_or_default(),
            asset,
        }))
    }

    /// The hash in a `sha256sum`-style file (`<hex>  <name>` or just `<hex>`).
    async fn checksum_file(&self, url: &str) -> Result<String> {
        let text = self.get_bytes(url, 4096).await?;
        let text = String::from_utf8_lossy(&text);
        text.split_whitespace()
            .next()
            .and_then(parse_sha256)
            .ok_or_else(|| DataError::Parse {
                what: "checksum file".into(),
                detail: url.into(),
            })
    }

    /// Download `asset` and check its SHA-256.
    pub async fn download(&self, asset: &Asset) -> Result<Vec<u8>> {
        let expected = asset.sha256.as_deref().ok_or_else(|| DataError::Parse {
            what: "release".into(),
            detail: format!("{} has no SHA-256 checksum", asset.name),
        })?;
        let bytes = self.get_bytes(&asset.url, MAX_ASSET_BYTES).await?;
        let actual = sha256_hex(&bytes);
        if actual != expected {
            return Err(DataError::Parse {
                what: asset.name.clone(),
                detail: format!("checksum mismatch: expected {expected}, got {actual}"),
            });
        }
        Ok(bytes)
    }

    async fn get_bytes(&self, url: &str, max: u64) -> Result<Vec<u8>> {
        if !url.starts_with(&self.download_prefix) {
            return Err(DataError::Parse {
                what: "download URL".into(),
                detail: format!("{url} is not a release file of {}", self.repo),
            });
        }
        let resp = self.client.get(url).timeout(DOWNLOAD_TIMEOUT).send().await?;
        if !resp.status().is_success() {
            return Err(DataError::Status {
                url: url.into(),
                status: resp.status().as_u16(),
            });
        }
        if resp.content_length().is_some_and(|n| n > max) {
            return Err(DataError::Parse {
                what: "download".into(),
                detail: format!("{url} is larger than {max} bytes"),
            });
        }
        let bytes = resp.bytes().await?;
        if bytes.len() as u64 > max {
            return Err(DataError::Parse {
                what: "download".into(),
                detail: format!("{url} is larger than {max} bytes"),
            });
        }
        Ok(bytes.to_vec())
    }
}

fn parse_sha256(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    (s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())).then_some(s)
}

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    exe.with_file_name(name)
}

/// Replace the program at `exe` with `bytes`. The running program keeps
/// running from `<exe>.old`; start `exe` again to use the new version.
pub fn install(exe: &Path, bytes: &[u8]) -> Result<()> {
    let new = sibling(exe, ".new");
    let old = sibling(exe, ".old");
    std::fs::write(&new, bytes)?;
    if old.exists() {
        // Left by an earlier update whose program is no longer running.
        if let Err(e) = std::fs::remove_file(&old) {
            let _ = std::fs::remove_file(&new);
            return Err(e.into());
        }
    }
    if let Err(e) = std::fs::rename(exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&new, exe) {
        // Put the running program back where it was.
        let _ = std::fs::rename(&old, exe);
        let _ = std::fs::remove_file(&new);
        return Err(e.into());
    }
    Ok(())
}

/// Remove the program a previous update replaced, if it is still there.
pub fn remove_old(exe: &Path) {
    let old = sibling(exe, ".old");
    if old.exists()
        && let Err(e) = std::fs::remove_file(&old)
    {
        tracing::debug!("could not remove {}: {e}", old.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    #[test]
    fn versions_parse_and_order() {
        assert_eq!(v("v1.2.3"), v("1.2.3"));
        assert_eq!(v("1.2.3+build.5"), v("1.2.3"));
        assert_eq!(v("0.1.0").to_string(), "0.1.0");
        assert_eq!(v("1.0.0-rc.1").to_string(), "1.0.0-rc.1");
        assert!(v("0.2.0") > v("0.1.9"));
        assert!(v("0.10.0") > v("0.9.0"));
        assert!(v("1.0.0") > v("1.0.0-rc.2"));
        assert!(v("1.0.0-rc.10") > v("1.0.0-rc.2"));
        assert!(v("1.0.0-beta") > v("1.0.0-alpha.9"));
        assert!(v("1.0.0-alpha.1") > v("1.0.0-alpha"));
        for bad in ["", "1.2", "1.2.3.4", "a.b.c", "1.2.3-", "v"] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?}");
        }
    }

    const HASH: &str = "11507a0e2f5e69d5dfa40a62a1bd7b6ee57e6bcd85c67c9b8431b36fff21c437";

    fn release_json(server: &str, assets: &str) -> String {
        format!(
            r#"{{"tag_name":"v0.2.0","html_url":"{server}/o/r/releases/tag/v0.2.0","body":"Notes",
                "draft":false,"prerelease":false,"assets":[{assets}]}}"#
        )
        .replace("SERVER", server)
    }

    async fn client(server: &MockServer) -> GitHubReleases {
        GitHubReleases::with_base(&server.uri(), &server.uri(), "o/r", "fondkoll-test").unwrap()
    }

    fn asset(name: &str, digest: Option<&str>) -> String {
        let digest = digest.map(|d| format!(r#","digest":"sha256:{d}""#)).unwrap_or_default();
        format!(
            r#"{{"name":"{name}","browser_download_url":"SERVER/o/r/releases/download/v0.2.0/{name}","size":3{digest}}}"#
        )
    }

    #[tokio::test]
    async fn latest_release_with_checksum_file_and_download() {
        let server = MockServer::start().await;
        let name = asset_name();
        let assets = format!("{},{}", asset(&name, None), asset(&format!("{name}.sha256"), None));
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases/latest"))
            .respond_with(ResponseTemplate::new(200).set_body_string(release_json(&server.uri(), &assets)))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/o/r/releases/download/v0.2.0/{name}.sha256")))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!("{}  {name}\n", HASH.to_uppercase())))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/o/r/releases/download/v0.2.0/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"new".to_vec()))
            .mount(&server)
            .await;

        let gh = client(&server).await;
        let r = gh.latest().await.unwrap().unwrap();
        assert_eq!(r.version, v("0.2.0"));
        assert_eq!(r.notes, "Notes");
        let a = r.asset.unwrap();
        assert_eq!(a.sha256.as_deref(), Some(sha256_hex(b"new").as_str()));
        assert_eq!(gh.download(&a).await.unwrap(), b"new");
    }

    #[tokio::test]
    async fn digest_field_is_used_and_a_wrong_checksum_is_refused() {
        let server = MockServer::start().await;
        let name = asset_name();
        let wrong = "0".repeat(64);
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases/latest"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(release_json(&server.uri(), &asset(&name, Some(&wrong)))),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/o/r/releases/download/v0.2.0/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"new".to_vec()))
            .mount(&server)
            .await;
        let gh = client(&server).await;
        let a = gh.latest().await.unwrap().unwrap().asset.unwrap();
        assert_eq!(a.sha256.as_deref(), Some(wrong.as_str()));
        let e = gh.download(&a).await.unwrap_err().to_string();
        assert!(e.contains("checksum mismatch"), "{e}");
    }

    #[tokio::test]
    async fn no_release_no_asset_and_foreign_urls() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases/latest"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        let gh = client(&server).await;
        assert!(gh.latest().await.unwrap().is_none());

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases/latest"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(release_json(&server.uri(), &asset("other.zip", None))),
            )
            .mount(&server)
            .await;
        let gh = client(&server).await;
        assert!(gh.latest().await.unwrap().unwrap().asset.is_none());

        let foreign = Asset {
            name: "x".into(),
            url: "https://example.com/x.exe".into(),
            size: 1,
            sha256: Some(HASH.into()),
        };
        assert!(
            gh.download(&foreign)
                .await
                .unwrap_err()
                .to_string()
                .contains("not a release file")
        );
        assert!(GitHubReleases::new("no-slash", "ua").is_err());
        assert!(GitHubReleases::new("o/r/../x", "ua").is_err());
    }

    #[test]
    fn install_swaps_the_program_and_keeps_the_old_one_aside() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("fondkoll.exe");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(dir.path().join("fondkoll.exe.old"), b"older").unwrap();
        install(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.path().join("fondkoll.exe.old")).unwrap(), b"old");
        assert!(!dir.path().join("fondkoll.exe.new").exists());
        remove_old(&exe);
        assert!(!dir.path().join("fondkoll.exe.old").exists());
    }

    #[test]
    fn failed_install_leaves_the_program_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("missing.exe");
        assert!(install(&exe, b"new").is_err());
        assert!(!dir.path().join("missing.exe.new").exists());
        assert!(!exe.exists());
    }
}
