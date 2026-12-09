// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::cache::MetadataCache;
use crate::domain::{OpenWrtOverview, OpenWrtVersions, ProfileList, Target, Version};

pub const USER_AGENT: &str = "BouwerOpenWrtFetcher/1.0";

#[derive(Clone)]
pub struct OpenWrtClient {
    base_url: String,
    cache: MetadataCache,
    conditional: Arc<Mutex<HashMap<String, CachedResponse>>>,
}

/// One conditionally fetched response: the server cache tags plus the body
/// they validated, so a `304 Not Modified` can reuse the body without
/// redownloading it.
#[derive(Clone, Default)]
struct CachedResponse {
    etag: Option<String>,
    last_modified: Option<String>,
    body: String,
}

impl OpenWrtClient {
    pub fn new(base_url: &str, cache: MetadataCache) -> Self {
        Self {
            base_url: base_url.to_string(),
            cache,
            conditional: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn fetch_profiles(&self, version: &Version) -> anyhow::Result<ProfileList> {
        // Releases are immutable; snapshots roll, so never serve or store
        // cached profiles for them. Otherwise added/renamed profiles stay
        // invisible until the cache is wiped by hand.
        if !version.snapshot
            && let Some(profiles) = self.cache.get_profiles(version).await
        {
            return Ok(profiles);
        }

        let path = upstream_version_path(version);
        let url = format!("{}/{path}/.overview.json", self.base_url);
        println!("Fetching profiles from {url}");
        let profiles = tokio::task::spawn_blocking(move || -> anyhow::Result<ProfileList> {
            let data: OpenWrtOverview = ureq::get(&url)
                .header("User-Agent", USER_AGENT)
                .call()?
                .body_mut()
                .read_json()?;
            Ok(data.profiles)
        })
        .await??;

        if !version.snapshot {
            self.cache.store_profiles(version, &profiles).await;
        }

        Ok(profiles)
    }

    pub async fn fetch_versions(&self) -> anyhow::Result<Vec<Version>> {
        let url = format!("{}/.versions.json", self.base_url);
        println!("Fetching versions from {url}");
        let overview = tokio::task::spawn_blocking(move || {
            Ok::<OpenWrtVersions, anyhow::Error>(
                ureq::get(&url)
                    .header("User-Agent", USER_AGENT)
                    .call()?
                    .body_mut()
                    .read_json::<OpenWrtVersions>()?,
            )
        })
        .await??;
        // `.versions.json` lists releases only; snapshots sort on top.
        // Drop any snapshot entries upstream may list to avoid duplicates.
        let mut versions = vec![Version::main_snapshot()];
        versions.extend(
            overview
                .snapshot_series()
                .iter()
                .map(Version::branch_snapshot),
        );
        versions.extend(overview.versions_list.into_iter().filter(|v| !v.snapshot));
        Ok(versions)
    }

    /// Current upstream revision of a rolling snapshot build for `target`
    /// (e.g. `r39060-8e9e284c88`), read from its `version.buildinfo`.
    /// Revisions are per target and roll with the snapshots, so the body is
    /// only reused after the server confirms it with `304 Not Modified`.
    pub async fn fetch_snapshot_revision(
        &self,
        version: &Version,
        target: &Target,
    ) -> anyhow::Result<String> {
        if !version.snapshot {
            anyhow::bail!("not a snapshot build");
        }
        let path = snapshot_revision_path(version, target);
        let url = format!("{}/{path}", self.base_url);
        let conditional = self.conditional.clone();
        tokio::task::spawn_blocking(move || {
            let cached = conditional
                .lock()
                .expect("conditional cache lock poisoned")
                .get(&url)
                .cloned()
                .unwrap_or_default();
            let mut request = ureq::get(&url).header("User-Agent", USER_AGENT);
            if let Some(tag) = &cached.etag {
                request = request.header("If-None-Match", tag.as_str());
            }
            if let Some(modified) = &cached.last_modified {
                request = request.header("If-Modified-Since", modified.as_str());
            }
            let mut response = request.call()?;
            if response.status() == ureq::http::StatusCode::NOT_MODIFIED {
                if cached.body.is_empty() {
                    anyhow::bail!("snapshot revision changed without a body");
                }
                return Ok(cached.body);
            }
            let revision = response.body_mut().read_to_string()?.trim().to_string();
            if revision.is_empty() {
                anyhow::bail!("empty snapshot revision");
            }
            conditional
                .lock()
                .expect("conditional cache lock poisoned")
                .insert(
                    url,
                    CachedResponse {
                        etag: response_header(&response, "etag"),
                        last_modified: response_header(&response, "last-modified"),
                        body: revision.clone(),
                    },
                );
            Ok(revision)
        })
        .await?
    }
}

/// One response header value, if present and visible as text.
fn response_header(response: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// Upstream directory for `version`: `snapshots` for the main trunk,
/// `releases/<version>` for releases and branch snapshots.
fn upstream_version_path(version: &Version) -> String {
    if version.is_main_snapshot() {
        "snapshots".to_string()
    } else {
        format!("releases/{version}")
    }
}

/// Path of the `version.buildinfo` file identifying a rolling snapshot
/// build, e.g. `snapshots/targets/x86/64/version.buildinfo`.
/// Revisions are per target; different targets can roll at different times.
fn snapshot_revision_path(version: &Version, target: &Target) -> String {
    format!(
        "{}/targets/{target}/version.buildinfo",
        upstream_version_path(version)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snapshot_revision_path() {
        let target = Target::from("x86/64");
        assert_eq!(
            snapshot_revision_path(&Version::main_snapshot(), &target),
            "snapshots/targets/x86/64/version.buildinfo"
        );
        let branch = Version::from("25.12-SNAPSHOT");
        assert_eq!(
            snapshot_revision_path(&branch, &target),
            "releases/25.12-SNAPSHOT/targets/x86/64/version.buildinfo"
        );
    }

    /// Live test: fetches real snapshot revisions from downloads.openwrt.org.
    /// Run with: `cargo test -- --ignored test_fetch_snapshot_revision_live`
    #[tokio::test]
    #[ignore]
    async fn test_fetch_snapshot_revision_live() -> anyhow::Result<()> {
        use crate::cache::MetadataCache;
        let cache = MetadataCache::new(&std::env::temp_dir().join("bouwer-rev-live-test"));
        let client = OpenWrtClient::new("https://downloads.openwrt.org", cache);
        let target = Target::from("x86/64");
        let revision = client
            .fetch_snapshot_revision(&Version::main_snapshot(), &target)
            .await?;
        assert!(revision.starts_with('r'), "unexpected revision {revision}");
        let repeat = client
            .fetch_snapshot_revision(&Version::main_snapshot(), &target)
            .await?;
        assert_eq!(revision, repeat);
        let branch = Version::from("25.12-SNAPSHOT");
        let branch_revision = client.fetch_snapshot_revision(&branch, &target).await?;
        assert!(
            branch_revision.starts_with('r'),
            "unexpected revision {branch_revision}"
        );
        assert!(
            client
                .fetch_snapshot_revision(&Version::from("25.12.6"), &target)
                .await
                .is_err()
        );
        assert!(
            client
                .fetch_snapshot_revision(&Version::main_snapshot(), &Target::from(""))
                .await
                .is_err()
        );
        Ok(())
    }
}
