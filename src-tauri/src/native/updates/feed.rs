//! The only network endpoints used by the desktop updater are GitHub Releases.
use super::{Result, VERSION};
use reqwest::{
    blocking::{Client, Response},
    header::ACCEPT,
    redirect, StatusCode,
};
use semver::Version;
use serde::Deserialize;
use std::{
    env::consts::{ARCH, OS},
    io::Read,
    time::Duration,
};

const REPOSITORY: &str = "HYPExMon5ter/hypewave";
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_BYTES: u64 = 160 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(super) struct Release {
    pub version: Version,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug)]
pub(super) enum Latest {
    Unpublished,
    Current,
    Available(Release),
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

pub(super) fn releases_page() -> String {
    format!("https://github.com/{REPOSITORY}/releases")
}

impl Release {
    pub fn notes(&self) -> String {
        format!("{}/tag/v{}", releases_page(), self.version)
    }

    // Do not follow a URL, executable name or destination supplied by release notes.
    fn url(&self) -> String {
        format!(
            "{}/download/v{}/{}",
            releases_page(),
            self.version,
            asset_name(OS, ARCH)
        )
    }

    pub fn download(&self) -> Result<Response> {
        let response = client(300)?
            .get(self.url())
            .send()
            .map_err(|_| "Download interrupted. Check your connection and retry.")?;
        if response.status() != StatusCode::OK
            || response.content_length().is_some_and(|n| n != self.bytes)
        {
            return Err("The download is missing or its size changed. Check again.".into());
        }
        Ok(response)
    }
}

fn asset_name(os: &str, arch: &str) -> String {
    let suffix = match os {
        "windows" => ".exe",
        "macos" => ".zip",
        _ => "",
    };
    format!("HYPEWave-{os}-{arch}{suffix}")
}

fn allowed_redirect(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "api.github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
}

fn client(seconds: u64) -> Result<Client> {
    Client::builder()
        .https_only(true)
        .user_agent(concat!("HYPEWave/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(seconds))
        .redirect(redirect::Policy::custom(|a| {
            if a.previous().len() <= 5 && allowed_redirect(a.url()) {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .build()
        .map_err(|_| "Could not initialize the secure connection.".into())
}

pub(super) fn check() -> Result<Latest> {
    let response = client(16)?
        .get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .header(ACCEPT, "application/vnd.github+json")
        .send()
        .map_err(|_| "Could not reach GitHub. Check your connection and try again.")?;
    match response.status() {
        StatusCode::NOT_FOUND => Ok(Latest::Unpublished),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            Err("GitHub limited update checks. Try again later.".into())
        }
        StatusCode::OK => parse(response, VERSION, &asset_name(OS, ARCH)),
        _ => Err("GitHub could not return a release. Try again later.".into()),
    }
}

fn parse(reader: impl Read, current: &str, name: &str) -> Result<Latest> {
    let mut data = Vec::new();
    let invalid = "GitHub returned invalid release information.";
    reader
        .take(MAX_METADATA + 1)
        .read_to_end(&mut data)
        .map_err(|_| invalid)?;
    if data.len() as u64 > MAX_METADATA {
        return Err(invalid.into());
    }
    let metadata: Metadata = serde_json::from_slice(&data).map_err(|_| invalid)?;
    if metadata.draft || metadata.prerelease {
        return Ok(Latest::Unpublished);
    }
    let version =
        Version::parse(metadata.tag_name.strip_prefix('v').ok_or(invalid)?).map_err(|_| invalid)?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return Ok(Latest::Unpublished);
    }
    let installed = Version::parse(current).map_err(|_| "Invalid installed version.")?;
    if !version.cmp_precedence(&installed).is_gt() {
        return Ok(Latest::Current);
    }
    let mut matches = metadata.assets.into_iter().filter(|a| a.name == name);
    let Some(asset) = matches.next() else {
        return Err(format!(
            "v{version} has no download for this system. See GitHub Releases."
        ));
    };
    if matches.next().is_some()
        || asset.state != "uploaded"
        || !(1..=MAX_BYTES).contains(&asset.size)
    {
        return Err(
            "This release has an incomplete or ambiguous download. Check again later.".into(),
        );
    }
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub has no valid SHA-256 digest for this download.")?
        .to_ascii_lowercase();
    Ok(Latest::Available(Release {
        version,
        bytes: asset.size,
        sha256,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const NAME: &str = "HYPEWave-windows-x86_64.exe";
    fn fixture() -> Value {
        json!({"tag_name":"v0.10.0", "draft":false, "prerelease":false,
        "assets":[{"name":"unrelated", "state":"uploaded","size":0},
        {"name":NAME, "state":"uploaded","size":72,"digest":format!("sha256:{}", "ac".repeat(32)),
        "browser_download_url":"https://unrelated.example/file"}]})
    }
    fn read(f: &Value) -> Result<Latest> {
        parse(f.to_string().as_bytes(), "0.9.0", NAME)
    }

    #[test]
    fn stable_platform_assets_and_numeric_order() {
        assert_eq!(asset_name("windows", "x86_64"), NAME);
        assert_eq!(asset_name("linux", "x86_64"), "HYPEWave-linux-x86_64");
        assert_eq!(asset_name("macos", "aarch64"), "HYPEWave-macos-aarch64.zip");
        let mut f = fixture();
        let Latest::Available(r) = read(&f).unwrap() else {
            panic!()
        };
        assert_eq!(r.bytes, 72);
        assert_eq!(
            r.url(),
            format!(
                "https://github.com/HYPExMon5ter/hypewave/releases/download/v0.10.0/{}",
                asset_name(OS, ARCH)
            )
        );
        for tag in ["v0.9.0", "v0.8.1"] {
            f["tag_name"] = tag.into();
            assert!(matches!(read(&f), Ok(Latest::Current)));
        }
        assert!(matches!(
            parse(fixture().to_string().as_bytes(), "0.10.0+local", NAME),
            Ok(Latest::Current)
        ));
    }

    #[test]
    fn ignore_drafts_and_preview_releases_and_reject_invalid_tags() {
        for flag in ["draft", "prerelease"] {
            let mut f = fixture();
            f[flag] = true.into();
            assert!(matches!(read(&f), Ok(Latest::Unpublished)));
        }
        for tag in ["v2.0.0-alpha", "v2.0.0+local"] {
            let mut f = fixture();
            f["tag_name"] = tag.into();
            assert!(matches!(read(&f), Ok(Latest::Unpublished)));
        }
        for tag in ["v2.0.0/../bad", "v01.2.3", "new", "2.0.0"] {
            let mut f = fixture();
            f["tag_name"] = tag.into();
            assert!(read(&f).is_err());
        }
    }

    #[test]
    fn require_one_bounded_uploaded_matching_file_with_digest() {
        for (key, value) in [
            ("name", json!("HYPEWave-windows-aarch64.exe")),
            ("size", json!(0)),
            ("size", json!(MAX_BYTES + 1)),
            ("state", json!("starter")),
            ("digest", json!(null)),
            ("digest", json!("sha256:bad")),
            ("digest", json!(format!("sha256:{}", "g".repeat(64)))),
        ] {
            let mut f = fixture();
            f["assets"][1][key] = value;
            assert!(read(&f).is_err());
        }
        let mut f = fixture();
        f["assets"][0] = f["assets"][1].clone();
        assert!(read(&f).is_err());
        assert!(parse(std::io::repeat(b' '), "1.0.0", NAME).is_err());
    }

    #[test]
    fn only_https_github_redirects() {
        for url in [
            "https://github.com/x",
            "https://release-assets.githubusercontent.com/a?b=c",
        ] {
            assert!(allowed_redirect(&url.parse().unwrap()));
        }
        for url in [
            "http://github.com/x",
            "https://github.com:9999/a",
            "https://github.com.example/x",
            "https://foo@github.com/x",
        ] {
            assert!(!allowed_redirect(&url.parse().unwrap()));
        }
    }
}
