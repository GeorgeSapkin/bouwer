// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

use bollard::container::LogOutput;
use bollard::errors::Error as BollardError;
use bollard::models::CreateImageInfo;
use futures_util::Stream;
use std::path::{Path, PathBuf};

use crate::containers::{ContainerGuard, Containers, LogStreamExt, Volume};
use crate::domain::{Feed, ImageTag, PackageList, ProfileId, Target, Version};

pub struct BuildArgs<'args> {
    pub profile_id: ProfileId,
    pub packages: PackageList,
    pub extra_image_name: Option<&'args str>,
    pub rootfs_size: Option<u32>,
    pub disabled_services: Option<&'args str>,
    pub overlay_path: Option<&'args str>,
}

impl From<BuildArgs<'_>> for Vec<String> {
    fn from(args: BuildArgs<'_>) -> Self {
        let mut cmd = vec![
            "make".to_string(),
            "image".to_string(),
            format!("PROFILE={}", args.profile_id),
            format!("PACKAGES={}", args.packages),
        ];

        let optional_vars = [
            args.extra_image_name
                .map(|v| format!("EXTRA_IMAGE_NAME={v}")),
            args.rootfs_size.map(|v| format!("ROOTFS_PARTSIZE={v}")),
            args.disabled_services
                .map(|v| format!("DISABLED_SERVICES={v}")),
            args.overlay_path.map(|_| "FILES=/overlay".to_string()),
        ];

        cmd.extend(optional_vars.into_iter().flatten());
        cmd
    }
}

pub struct ImageBuilder {
    build_path: PathBuf,
    containers: Containers,
    image_tag: ImageTag,
}

impl ImageBuilder {
    pub fn new(
        containers: Containers,
        image_base: &str,
        build_path: &Path,
        version: &Version,
        target: &Target,
    ) -> Self {
        let image_tag = ImageTag::new(target, version, image_base);

        Self {
            build_path: build_path.to_path_buf(),
            containers,
            image_tag,
        }
    }

    pub async fn build_firmware(
        &self,
        args: BuildArgs<'_>,
        feeds: &[Feed],
    ) -> anyhow::Result<ContainerGuard<impl Stream<Item = Result<LogOutput, BollardError>>>> {
        let mut volumes = self.get_build_volumes(args.overlay_path.map(Path::new));
        volumes.extend(self.stage_feeds(feeds).await?);
        self.containers.run(&self.image_tag, args, volumes).await
    }

    pub fn download(&self) -> impl Stream<Item = Result<CreateImageInfo, BollardError>> {
        self.containers.pull_image(&self.image_tag)
    }

    pub async fn exists(&self) -> bool {
        self.containers.image_exists(&self.image_tag).await
    }

    pub async fn fetch_package_list(&self, profile_id: &ProfileId) -> anyhow::Result<PackageList> {
        let stdout = {
            let stream = self
                .containers
                .run(
                    &self.image_tag,
                    vec!["make".to_string(), "info".to_string()],
                    vec![],
                )
                .await?;
            stream.read_to_string().await?
        };

        let mut default_pkgs = String::new();
        let mut device_pkgs = String::new();
        let mut in_profile_block = false;
        let profile_prefix = format!("{profile_id}:");

        for line in stdout.lines() {
            let trimmed = line.trim();
            if let Some(pkgs) = trimmed.strip_prefix("Default Packages:") {
                default_pkgs = pkgs.trim().to_string();
            } else if trimmed.starts_with(&profile_prefix) {
                in_profile_block = true;
            } else if in_profile_block && let Some(pkgs) = trimmed.strip_prefix("Packages:") {
                device_pkgs = pkgs.trim().to_string();
                break; // Found both, exit
            }
        }

        let result = format!("{default_pkgs} {device_pkgs}");
        Ok(result.as_str().into())
    }

    pub async fn wait_until_ready(&self) -> bool {
        self.containers.wait_for_image(&self.image_tag, 10).await
    }

    /// Merges stock and custom feed URLs, deduplicated, skipping blanks.
    fn merge_repositories(stock: &str, feeds: &[Feed]) -> String {
        let mut urls: Vec<&str> = stock
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        for feed in feeds {
            let url = feed.url.trim();
            if !url.is_empty() && !urls.contains(&url) {
                urls.push(url);
            }
        }
        urls.join("\n")
    }

    /// Key filename for a feed; sanitized so it can never escape the keys dir.
    pub(crate) fn feed_key_filename(name: &str) -> String {
        let mut base: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if base.trim_matches('.').is_empty() {
            base = "feed".to_string();
        }
        format!("{base}.pem")
    }

    /// Stages custom feeds for a build: reads the stock repositories list
    /// from the image, writes the merged file plus key files under the
    /// build dir, and returns bind mounts over `/builder/repositories`
    /// and into `/builder/keys/`. Empty feeds need no work at all.
    async fn stage_feeds(&self, feeds: &[Feed]) -> anyhow::Result<Vec<Volume>> {
        if feeds.is_empty() {
            return Ok(Vec::new());
        }

        for feed in feeds {
            if feed.name.trim().is_empty() {
                anyhow::bail!("Custom feed needs a name");
            }
            let url = feed.url.trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                anyhow::bail!(
                    "Custom feed '{}' needs an http(s) URL, got '{url}'",
                    feed.name
                );
            }
            if feed.key_pem.as_ref().map_or(true, |k| k.trim().is_empty()) {
                anyhow::bail!(
                    "Custom feed '{}' needs a public key; unsigned feeds are not supported",
                    feed.name
                );
            }
        }

        let stream = self
            .containers
            .run(
                &self.image_tag,
                vec!["cat".to_string(), "/builder/repositories".to_string()],
                vec![],
            )
            .await?;
        let stock = stream.read_to_string().await?;

        let dir = self.build_path.join("feeds");
        tokio::fs::create_dir_all(dir.join("keys")).await?;
        tokio::fs::write(
            dir.join("repositories"),
            Self::merge_repositories(&stock, feeds),
        )
        .await?;

        let mut volumes = vec![Volume {
            src: dir.join("repositories"),
            dest: PathBuf::from("/builder/repositories"),
        }];
        for feed in feeds {
            let key_path = dir.join("keys").join(Self::feed_key_filename(&feed.name));
            tokio::fs::write(&key_path, feed.key_pem.as_deref().unwrap_or_default()).await?;
            volumes.push(Volume {
                src: key_path,
                dest: PathBuf::from("/builder/keys").join(Self::feed_key_filename(&feed.name)),
            });
        }
        Ok(volumes)
    }

    fn get_build_volumes(&self, overlay_path: Option<&Path>) -> Vec<Volume> {
        let dl_path = self.build_path.join("dl");
        let mut volumes = vec![
            Volume {
                src: self.build_path.clone(),
                dest: PathBuf::from("/builder/bin/targets"),
            },
            Volume {
                src: dl_path,
                dest: PathBuf::from("/builder/dl"),
            },
        ];

        if let Some(path) = overlay_path {
            volumes.push(Volume {
                src: path.to_path_buf(),
                dest: PathBuf::from("/overlay"),
            });
        }

        volumes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_args_minimal() {
        let original_packages: PackageList = "pkg1 pkg2 pkg3".into();
        let mut packages: PackageList = "pkg1 pkg3".into();
        packages.extend(&original_packages, false);

        let args = BuildArgs {
            profile_id: "test-profile".into(),
            packages,
            extra_image_name: None,
            rootfs_size: None,
            disabled_services: None,
            overlay_path: None,
        };

        let cmd: Vec<String> = args.into();
        assert_eq!(
            cmd,
            vec![
                "make".to_string(),
                "image".to_string(),
                "PROFILE=test-profile".to_string(),
                "PACKAGES=pkg1 pkg3 -pkg2".to_string(),
            ]
        );
    }

    #[test]
    fn test_build_args_full() {
        let original_packages: PackageList = "pkg1 pkg2 pkg3".into();
        let mut packages: PackageList = "pkg1 pkg3".into();
        packages.extend(&original_packages, false);

        let args = BuildArgs {
            profile_id: "test-profile".into(),
            packages,
            extra_image_name: Some("custom-name"),
            rootfs_size: Some(256),
            disabled_services: Some("service1 service2"),
            overlay_path: Some("/path/to/overlay"),
        };

        let cmd: Vec<String> = args.into();
        assert_eq!(
            cmd,
            vec![
                "make".to_string(),
                "image".to_string(),
                "PROFILE=test-profile".to_string(),
                "PACKAGES=pkg1 pkg3 -pkg2".to_string(),
                "EXTRA_IMAGE_NAME=custom-name".to_string(),
                "ROOTFS_PARTSIZE=256".to_string(),
                "DISABLED_SERVICES=service1 service2".to_string(),
                "FILES=/overlay".to_string(),
            ]
        );
    }

    #[test]
    fn test_merge_repositories() {
        let stock = "https://a.example/x\nhttps://b.example/y\n";
        let feeds = vec![
            Feed {
                name: "custom".into(),
                url: "https://custom.example/feed".into(),
                key_pem: None,
            },
            // Duplicates and blanks are dropped.
            Feed {
                name: "dup".into(),
                url: "https://a.example/x".into(),
                key_pem: None,
            },
            Feed {
                name: "blank".into(),
                url: "   ".into(),
                key_pem: None,
            },
        ];
        assert_eq!(
            ImageBuilder::merge_repositories(stock, &feeds),
            "https://a.example/x\nhttps://b.example/y\nhttps://custom.example/feed"
        );
    }

    #[test]
    fn test_feed_key_filename() {
        assert_eq!(ImageBuilder::feed_key_filename("custom"), "custom.pem");
        assert_eq!(ImageBuilder::feed_key_filename("../evil"), ".._evil.pem");
        assert_eq!(ImageBuilder::feed_key_filename("..."), "feed.pem");
    }

    #[tokio::test]
    async fn test_stage_feeds_empty_needs_no_container() {
        let containers = Containers::new().expect("container client builds without I/O");
        let builder = ImageBuilder::new(
            containers,
            "openwrt/imagebuilder",
            &std::env::temp_dir(),
            &Version::from("25.12.6"),
            &Target::from("x86/64"),
        );
        let volumes = builder.stage_feeds(&[]).await.expect("empty feeds");
        assert!(volumes.is_empty());
    }

    /// Live test: reads the stock repositories file from a real downloaded
    /// builder image, merges a custom feed, and stages mountable files.
    /// Needs a container engine and the image, e.g.
    /// `docker pull openwrt/imagebuilder:x86-64-25.12.6`.
    /// Run with: `cargo test -- --ignored test_stage_feeds_live`
    #[tokio::test]
    #[ignore]
    async fn test_stage_feeds_live() -> anyhow::Result<()> {
        let containers = Containers::new()?;
        assert!(containers.is_available().await);
        let dir = std::env::temp_dir().join("bouwer-feeds-live-test");
        let builder = ImageBuilder::new(
            containers,
            "openwrt/imagebuilder",
            &dir,
            &Version::from("25.12.6"),
            &Target::from("x86/64"),
        );
        let feeds = vec![Feed {
            name: "custom".into(),
            url: "https://custom.example/feed".into(),
            key_pem: Some("PEM".into()),
        }];
        let volumes = builder.stage_feeds(&feeds).await?;
        assert_eq!(volumes.len(), 2);
        let content = tokio::fs::read_to_string(dir.join("feeds").join("repositories")).await?;
        assert!(content.contains("downloads.openwrt.org"));
        assert!(content.contains("https://custom.example/feed"));
        let key =
            tokio::fs::read_to_string(dir.join("feeds").join("keys").join("custom.pem")).await?;
        assert_eq!(key, "PEM");
        let _ = tokio::fs::remove_dir_all(&dir).await;
        Ok(())
    }
}
