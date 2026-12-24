//! The GitHub Releases API: fetching and choosing the release to offer.
//!
//! - A stable app (`0.2.0`) asks `GET /repos/<repo>/releases/latest`,
//!   which GitHub answers with the newest release that is neither a draft
//!   nor marked pre-release. A tag that is a semver pre-release
//!   (`v0.3.0-rc.1`) is ignored even if it was not marked.
//! - A pre-release app (`0.3.0-rc.1`) asks `GET /repos/<repo>/releases`
//!   and also considers pre-releases, so testers move from one release
//!   candidate to the next and then to the final release.
//!
//! Tags are `v<semver>`; anything that does not parse is skipped.

use semver::Version;
use serde::Deserialize;

use crate::Platform;

/// A file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

/// One release as the API returns it (only the fields used).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiRelease {
    pub tag_name: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl ApiRelease {
    /// The tag as a version (`v1.2.3` or `1.2.3`).
    pub fn version(&self) -> Option<Version> {
        let tag = self.tag_name.trim();
        Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
    }
}

/// Whether `candidate` may be offered to an app at `current`. Never an
/// older or equal version; pre-releases only to pre-release apps.
pub fn is_offerable(current: &Version, candidate: &Version, marked_prerelease: bool) -> bool {
    let candidate_pre = !candidate.pre.is_empty() || marked_prerelease;
    if candidate_pre && current.pre.is_empty() {
        return false;
    }
    candidate > current
}

/// The newest offerable release among `releases`, if any.
pub fn choose(current: &Version, releases: &[ApiRelease]) -> Option<(Version, ApiRelease)> {
    releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| r.version().map(|v| (v, r)))
        .filter(|(v, r)| is_offerable(current, v, r.prerelease))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(v, r)| (v, r.clone()))
}

/// The update file's name for a version, as `xtask dist` and the Inno
/// script name it.
pub fn asset_name(version: &Version, platform: Platform) -> String {
    match platform {
        Platform::WindowsX64 => format!("rusty-darts-{version}-windows-x86_64-setup.exe"),
        Platform::LinuxX64 => format!("rusty-darts-{version}-linux-x86_64.tar.gz"),
    }
}

/// The signature's name for an update file.
pub fn signature_name(asset: &str) -> String {
    format!("{asset}.minisig")
}

/// The update file and its signature in a release, if both are there.
pub fn find_assets<'a>(
    release: &'a ApiRelease,
    version: &Version,
    platform: Platform,
) -> Option<(&'a Asset, &'a Asset)> {
    let name = asset_name(version, platform);
    let sig = signature_name(&name);
    let file = release.assets.iter().find(|a| a.name == name)?;
    let signature = release.assets.iter().find(|a| a.name == sig)?;
    Some((file, signature))
}
