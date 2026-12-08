// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

use bollard::container::LogOutput;
use bollard::errors::Error as BollardError;
use bollard::models::CreateImageInfo;
use futures_util::Stream;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use crate::containers::{ContainerGuard, Containers, LogStreamExt, Volume};
use crate::domain::{ImageTag, PackageList, ProfileId, Target, Version};

pub struct BuildArgs<'args> {
    pub profile_id: ProfileId,
    pub packages: PackageList,
    pub extra_image_name: Option<&'args str>,
    pub rootfs_size: Option<u32>,
    pub disabled_services: Option<&'args str>,
    pub overlay_path: Option<&'args str>,
    pub firstboot_script: Option<&'args str>,
}

impl From<BuildArgs<'_>> for Vec<String> {
    fn from(args: BuildArgs<'_>) -> Self {
        let mut cmd = vec![
            "make".to_string(),
            "image".to_string(),
            format!("PROFILE={}", args.profile_id),
            format!("PACKAGES={}", args.packages),
        ];

        let files_var = if args.firstboot_script.is_some_and(|s| !s.trim().is_empty()) {
            Some("FILES=/files")
        } else {
            args.overlay_path.map(|_| "FILES=/overlay")
        };
        let optional_vars = [
            args.extra_image_name
                .map(|v| format!("EXTRA_IMAGE_NAME={v}")),
            args.rootfs_size.map(|v| format!("ROOTFS_PARTSIZE={v}")),
            args.disabled_services
                .map(|v| format!("DISABLED_SERVICES={v}")),
            files_var.map(str::to_string),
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
    ) -> anyhow::Result<ContainerGuard<impl Stream<Item = Result<LogOutput, BollardError>>>> {
        let files_dir = self
            .stage_files(args.overlay_path.map(Path::new), args.firstboot_script)
            .await?;
        let volumes =
            self.get_build_volumes(args.overlay_path.map(Path::new), files_dir.as_deref());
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

    fn get_build_volumes(
        &self,
        overlay_path: Option<&Path>,
        files_dir: Option<&Path>,
    ) -> Vec<Volume> {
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

        if let Some(dir) = files_dir {
            volumes.push(Volume {
                src: dir.to_path_buf(),
                dest: PathBuf::from("/files"),
            });
        } else if let Some(path) = overlay_path {
            volumes.push(Volume {
                src: path.to_path_buf(),
                dest: PathBuf::from("/overlay"),
            });
        }

        volumes
    }

    /// Stages the image builder `FILES` dir: the overlay tree (if any) plus
    /// the first-boot script as `etc/uci-defaults/95-bouwer-firstboot`.
    /// Returns `None` when there is no script, leaving the legacy direct
    /// overlay mount untouched.
    async fn stage_files(
        &self,
        overlay_path: Option<&Path>,
        firstboot_script: Option<&str>,
    ) -> anyhow::Result<Option<PathBuf>> {
        let script = firstboot_script.map(str::trim).filter(|s| !s.is_empty());
        let Some(script) = script else {
            return Ok(None);
        };
        let script = script.to_string();
        let overlay = overlay_path.map(Path::to_path_buf);
        let dir = self.build_path.join("files");
        tokio::task::spawn_blocking(move || {
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            if let Some(overlay) = overlay {
                copy_tree(&overlay, &dir)?;
            }
            let uci_defaults = dir.join("etc/uci-defaults");
            std::fs::create_dir_all(&uci_defaults)?;
            let path = uci_defaults.join("95-bouwer-firstboot");
            std::fs::write(&path, script)?;
            #[cfg(unix)]
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            Ok::<PathBuf, anyhow::Error>(dir)
        })
        .await?
        .map(Some)
    }
}

/// Copies an overlay tree into the staged files dir, preserving symlinks so
/// the firmware sees the same tree a direct bind-mount would expose.
fn copy_tree(src: &Path, dst: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else if file_type.is_symlink() {
            copy_symlink(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_symlink(link: &Path, to: &Path) -> anyhow::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(link)?, to)?;
    Ok(())
}

#[cfg(not(unix))]
fn copy_symlink(link: &Path, to: &Path) -> anyhow::Result<()> {
    let _ = (link, to);
    anyhow::bail!("overlay symlinks need Unix when combined with a first-boot script");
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
            firstboot_script: None,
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
            firstboot_script: None,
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

    fn test_build_args(overlay_path: Option<&str>, firstboot_script: Option<&str>) -> Vec<String> {
        let args = BuildArgs {
            profile_id: "test-profile".into(),
            packages: "pkg1".into(),
            extra_image_name: None,
            rootfs_size: None,
            disabled_services: None,
            overlay_path,
            firstboot_script,
        };
        args.into()
    }

    #[test]
    fn test_build_args_firstboot_script() {
        let cmd = test_build_args(None, Some("#!/bin/sh\necho hi"));
        assert!(cmd.contains(&"FILES=/files".to_string()));
        assert!(!cmd.iter().any(|a| a == "FILES=/overlay"));

        let cmd = test_build_args(Some("/path/to/overlay"), Some("#!/bin/sh"));
        assert!(cmd.contains(&"FILES=/files".to_string()));

        let cmd = test_build_args(Some("/path/to/overlay"), Some("   \n  "));
        assert!(cmd.contains(&"FILES=/overlay".to_string()));
    }

    fn test_builder(build_path: &Path) -> ImageBuilder {
        let containers = Containers::new().expect("container client builds without I/O");
        ImageBuilder::new(
            containers,
            "openwrt/imagebuilder",
            build_path,
            &Version::from("25.12.6"),
            &Target::from("x86/64"),
        )
    }

    #[tokio::test]
    async fn test_stage_files_none() {
        let dir = std::env::temp_dir().join("bouwer-stage-none-test");
        let builder = test_builder(&dir);
        let staged = builder.stage_files(None, None).await.expect("staging");
        assert!(staged.is_none());
        let staged = builder
            .stage_files(Some(Path::new("/path/to/overlay")), None)
            .await
            .expect("staging");
        assert!(staged.is_none());
    }

    #[tokio::test]
    async fn test_stage_files_script() {
        let dir = std::env::temp_dir().join("bouwer-stage-script-test");
        let _ = std::fs::remove_dir_all(&dir);
        let builder = test_builder(&dir);
        // Stale content from a previous build never leaks in.
        std::fs::create_dir_all(dir.join("files")).expect("setup");
        std::fs::write(dir.join("files").join("stale"), "stale").expect("setup");
        let staged = builder
            .stage_files(None, Some("#!/bin/sh\necho hi"))
            .await
            .expect("staging")
            .expect("staged dir");
        assert_eq!(staged, dir.join("files"));
        let script_path = staged.join("etc/uci-defaults/95-bouwer-firstboot");
        assert_eq!(
            std::fs::read_to_string(&script_path).expect("script"),
            "#!/bin/sh\necho hi"
        );
        assert!(!staged.join("stale").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&script_path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_stage_files_overlay_merge() {
        let dir = std::env::temp_dir().join("bouwer-stage-merge-test");
        let _ = std::fs::remove_dir_all(&dir);
        let overlay = dir.join("overlay");
        std::fs::create_dir_all(overlay.join("etc/config")).expect("setup");
        std::fs::write(overlay.join("etc/config/network"), "config").expect("setup");
        #[cfg(unix)]
        std::os::unix::fs::symlink("network", overlay.join("etc/config/link")).expect("setup");
        let builder = test_builder(&dir);
        let staged = builder
            .stage_files(Some(&overlay), Some("#!/bin/sh"))
            .await
            .expect("staging")
            .expect("staged dir");
        assert_eq!(
            std::fs::read_to_string(staged.join("etc/config/network")).expect("overlay file"),
            "config"
        );
        assert_eq!(
            std::fs::read_to_string(staged.join("etc/uci-defaults/95-bouwer-firstboot"))
                .expect("script"),
            "#!/bin/sh"
        );
        #[cfg(unix)]
        assert!(
            std::fs::symlink_metadata(staged.join("etc/config/link"))
                .expect("link")
                .is_symlink()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
