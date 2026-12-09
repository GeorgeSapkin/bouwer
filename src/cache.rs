// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

use crate::domain::{PackageList, ProfileId, ProfileList, Target, Version};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const DELIM: &str = "-";
const PACKAGES_PREFIX: &str = "packages";
const PROFILES_PREFIX: &str = "profiles";
const SUFFIX: &str = ".json";

#[derive(Serialize, Deserialize)]
struct PackageCacheRecord {
    packages: PackageList,
}

#[derive(Clone)]
pub struct MetadataCache {
    cache_path: PathBuf,
}

impl MetadataCache {
    pub fn new(cache_path: &Path) -> Self {
        Self {
            cache_path: cache_path.to_path_buf(),
        }
    }

    pub async fn get_profiles(&self, version: &Version) -> Option<ProfileList> {
        let cache_file = self.get_profile_path(version);
        let content = tokio::fs::read_to_string(&cache_file).await.ok()?;
        let profiles = serde_json::from_str::<ProfileList>(&content).ok()?;

        println!("Using cached profiles from {}", cache_file.display());
        Some(profiles)
    }

    pub async fn store_profiles(&self, version: &Version, profiles: &ProfileList) {
        let _ = tokio::fs::create_dir_all(&self.cache_path).await;
        let cache_file = self.get_profile_path(version);

        if let Ok(content) = serde_json::to_string(&profiles) {
            println!("Caching profiles to {}", cache_file.display());
            let _ = tokio::fs::write(&cache_file, content).await;
        }
    }

    pub async fn get_packages(
        &self,
        version: &Version,
        target: &Target,
        profile_id: &ProfileId,
    ) -> Option<PackageList> {
        let cache_file = self.get_package_path(version, target, profile_id);
        let content = tokio::fs::read_to_string(&cache_file).await.ok()?;
        let cached = serde_json::from_str::<PackageCacheRecord>(&content).ok()?;

        println!("Using cached packages from {}", cache_file.display());
        Some(cached.packages)
    }

    pub async fn store_packages(
        &self,
        version: &Version,
        target: &Target,
        profile_id: &ProfileId,
        packages: &PackageList,
    ) {
        if packages.is_empty() {
            return;
        }

        let _ = tokio::fs::create_dir_all(&self.cache_path).await;
        let cache_file = self.get_package_path(version, target, profile_id);
        let cache_data = PackageCacheRecord {
            packages: packages.clone(),
        };
        if let Ok(content) = serde_json::to_string(&cache_data) {
            println!("Caching packages to {}", cache_file.display());
            let _ = tokio::fs::write(&cache_file, content).await;
        }
    }

    pub async fn remove_orphaned_packages(&self, keep: &[(Version, Target)]) {
        let mut orphaned = Vec::new();

        let Ok(mut entries) = tokio::fs::read_dir(&self.cache_path).await else {
            return;
        };
        let prefix = format!("{PACKAGES_PREFIX}{DELIM}");
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(OsStr::to_str) else {
                continue;
            };

            // Use strip instead of trim as a filter
            let Some(stem) = name
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(SUFFIX))
            else {
                continue;
            };

            // Skip unparseable names
            let Some(key) = parse_packages_stem(stem) else {
                continue;
            };

            if !keep.contains(&key) {
                orphaned.push(path);
            }
        }

        for path in orphaned {
            match tokio::fs::remove_file(&path).await {
                Ok(()) => println!("Removed orphaned packages from {}", path.display()),
                Err(e) => eprintln!(
                    "Failed to remove orphaned packages from {}: {e}",
                    path.display()
                ),
            }
        }
    }

    fn get_profile_path(&self, version: &Version) -> PathBuf {
        self.cache_path
            .join(format!("{PROFILES_PREFIX}{DELIM}{version}{SUFFIX}"))
    }

    fn get_package_path(
        &self,
        version: &Version,
        target: &Target,
        profile_id: &ProfileId,
    ) -> PathBuf {
        self.cache_path.join(format!(
            "{PACKAGES_PREFIX}{DELIM}{version}{DELIM}{}{DELIM}{profile_id}{SUFFIX}",
            target.to_slug()
        ))
    }
}

fn parse_packages_stem(stem: &str) -> Option<(Version, Target)> {
    // The version spans at most two dash-separated parts ("25.12.6",
    // "25.12.0-rc5", "25.12-SNAPSHOT"); try the longest leading run first
    // so it wins over a shorter prefix that also parses as a `Version`.
    let parts: Vec<&str> = stem.split(DELIM).collect();
    for n in (1..=2).rev() {
        if parts.len() < n + 2 {
            continue;
        }
        let candidate = parts[..n].join(DELIM);
        let version = Version::from(candidate.as_str());
        if version.to_string() == candidate {
            return Some((
                version,
                Target {
                    target: parts[n].to_string(),
                    subtarget: parts[n + 1].to_string(),
                },
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_packages_stem() {
        let target = Target {
            target: "x86".to_string(),
            subtarget: "64".to_string(),
        };
        assert_eq!(
            parse_packages_stem("25.12.6-x86-64-generic"),
            Some((Version::from("25.12.6"), target.clone()))
        );
        assert_eq!(
            parse_packages_stem("25.12.0-rc5-x86-64-generic"),
            Some((Version::from("25.12.0-rc5"), target.clone()))
        );
        assert_eq!(
            parse_packages_stem("25.12-SNAPSHOT-x86-64-generic"),
            Some((Version::from("25.12-SNAPSHOT"), target.clone()))
        );
        assert_eq!(
            parse_packages_stem("SNAPSHOT-x86-64-generic"),
            Some((Version::from("SNAPSHOT"), target.clone()))
        );
        assert_eq!(
            parse_packages_stem("25.12.6-qualcommbe-ipq95xx-8devices_kiwi-dvk"),
            Some((
                Version::from("25.12.6"),
                Target {
                    target: "qualcommbe".to_string(),
                    subtarget: "ipq95xx".to_string(),
                }
            ))
        );
        assert_eq!(parse_packages_stem("bogus"), None);
        assert_eq!(parse_packages_stem("25.12.6-x86"), None);
    }

    /// The parser only ever reads back stems our own writer produced.
    /// These shapes are live-observed upstream: `-rcN` releases fill a
    /// third of `.versions.json` (23 of 73 entries), dashed profile ids
    /// (e.g. `8devices_kiwi-dvk`) ship in `.overview.json`.
    #[test]
    fn test_package_path_stem_round_trip() {
        use std::ffi::OsStr;

        let cache = MetadataCache::new(Path::new("/tmp/bouwer-cache-round-trip"));
        for version in ["25.12.6", "25.12.0-rc5", "25.12-SNAPSHOT", "SNAPSHOT"] {
            for profile in ["generic", "8devices_kiwi-dvk"] {
                let path = cache.get_package_path(
                    &Version::from(version),
                    &Target::from("x86/64"),
                    &ProfileId::from(profile),
                );
                let name = path.file_name().and_then(OsStr::to_str).expect("name");
                let stem = name
                    .strip_prefix(&format!("{PACKAGES_PREFIX}{DELIM}"))
                    .and_then(|s| s.strip_suffix(SUFFIX))
                    .expect("stem");
                assert_eq!(
                    parse_packages_stem(stem),
                    Some((Version::from(version), Target::from("x86/64"))),
                    "round trip failed for {stem}"
                );
            }
        }
    }
}
