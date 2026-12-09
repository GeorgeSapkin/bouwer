// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

use crate::cache::MetadataCache;
use crate::domain::{OpenWrtOverview, OpenWrtVersions, ProfileList, Version};

pub const USER_AGENT: &str = "BouwerOpenWrtFetcher/1.0";

#[derive(Clone)]
pub struct OpenWrtClient {
    base_url: String,
    cache: MetadataCache,
}

impl OpenWrtClient {
    pub fn new(base_url: &str, cache: MetadataCache) -> Self {
        Self {
            base_url: base_url.to_string(),
            cache,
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

        let path = if version.is_main_snapshot() {
            "snapshots".to_string()
        } else {
            format!("releases/{version}")
        };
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
}
