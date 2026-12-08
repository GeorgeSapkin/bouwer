// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

//! Parsing of owut / Attended SysUpgrade JSON requests for import as presets.
//!
//! Imports are tolerant: absent or `null` fields fall back to defaults and
//! the available fields are used. Only genuinely unresolvable requests
//! (no target, no usable profile) abort, everything else warns.
//!
//! The request carries board identity (`profile`, `system_board.board_name`)
//! rather than builder profile ids, and an installed package map whose
//! versions are opkg/apk pins the builder re-resolves, so only the names
//! are used. Fields without a builder counterpart (`filesystem`, `efi`,
//! `url`, `rebuilder`, `request_hash`, `revision`, `client`, …) are ignored.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::domain::{
    Package, PackageList, Preset, Profile, ProfileId, ProfileList, Target, Version,
    deserialize_null_as_default, deserialize_u32_or_string,
};

/// An owut / Attended SysUpgrade JSON request.
#[derive(Debug, Deserialize)]
pub struct OwutRequest {
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub version: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub profile: String,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub target: String,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub packages: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "deserialize_u32_or_string")]
    pub rootfs_size_mb: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub system_board: SystemBoard,
}

#[derive(Debug, Default, Deserialize)]
pub struct SystemBoard {
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub board_name: String,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub release: BoardRelease,
}

#[derive(Debug, Default, Deserialize)]
pub struct BoardRelease {
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub version: String,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    pub target: String,
}

impl OwutRequest {
    /// Installed package names; versions are pins the builder re-resolves.
    pub fn package_names(&self) -> PackageList {
        self.packages
            .keys()
            .map(|name| Package::from(name.as_str()))
            .collect()
    }

    /// Board identity candidates: explicit profile first, then board name.
    pub fn board_ids(&self) -> [ProfileId; 2] {
        [
            ProfileId::from(self.profile.as_str()),
            ProfileId::from(self.system_board.board_name.as_str()),
        ]
    }

    /// Request target, falling back to the board release record.
    pub fn target(&self) -> Target {
        if self.target.is_empty() {
            Target::from(self.system_board.release.target.as_str())
        } else {
            Target::from(self.target.as_str())
        }
    }

    /// First non-empty version string: `version`, `branch`, board release.
    /// Used for display and preset metadata; matching still tries each
    /// candidate in order (see `match_version`).
    pub fn request_version(&self) -> &str {
        [
            self.version.as_str(),
            self.branch.as_deref().unwrap_or_default(),
            self.system_board.release.version.as_str(),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default()
    }

    /// Finds the request's version among loaded versions by exact string,
    /// trying `version`, `branch`, then the board release record. Returns
    /// `None` instead of failing so the caller can warn and keep the
    /// current selection.
    pub fn match_version<'v>(&self, versions: &'v [Version]) -> Option<&'v Version> {
        let branch = self.branch.as_deref().unwrap_or_default();
        let board_release = self.system_board.release.version.as_str();
        [self.version.as_str(), branch, board_release]
            .into_iter()
            .filter(|s| !s.is_empty())
            .filter_map(|s| versions.iter().find(|v| v.to_string() == s))
            .next()
    }

    /// Resolves a builder profile: exact board id first, else the target's
    /// `generic` profile. Returns the id to use, the profile, and whether
    /// the generic fallback applied.
    pub fn resolve_profile(
        &self,
        profiles: &ProfileList,
        target: &Target,
    ) -> Option<(ProfileId, Profile, bool)> {
        for id in self.board_ids() {
            if let Some(profile) = profiles.find_by_id_and_target(&id, target) {
                return Some((id, profile.clone(), false));
            }
        }
        profiles
            .iter()
            .find(|p| p.id.as_ref() == "generic" && p.target == *target)
            .map(|p| (p.id.clone(), p.clone(), true))
    }

    /// Builds the `Preset` for the already-resolved `version`, so the
    /// series always matches the version being applied to and no
    /// spurious compat warning fires.
    pub fn to_preset(&self, profile_id: &ProfileId, target: &Target, version: &Version) -> Preset {
        Preset {
            release_series: version.to_release_series(),
            target: target.clone(),
            profile_id: profile_id.clone(),
            extra_image_name: None,
            rootfs_size: self.rootfs_size_mb,
            packages: self.package_names(),
            disabled_services: None,
            overlay_path: None,
        }
    }
}
/// Defaults shadowed by an installed same-stem variant (`dnsmasq-full`
/// shadows `dnsmasq`) or a known replacement pair. Only these are recorded
/// as removed on import: plain absences (e.g. cross-release renames like
/// `netifd`) stay installed, since force-removing core defaults on the basis
/// of name drift risks a broken image.
const REPLACEMENT_PAIRS: &[(&str, &str)] = &[("ca-bundle", "ca-certificates")];

fn shadows(installed_name: &str, default_name: &str) -> bool {
    installed_name.strip_suffix("-full") == Some(default_name)
        || REPLACEMENT_PAIRS.contains(&(default_name, installed_name))
}

/// Splits builder `originals` into what an import keeps enabled plus the
/// removals to record. Returns `(core_packages, removed_display)`: core
/// feeds `-pkg` args at build time, so it carries the installed set plus
/// the shadowed defaults as disabled.
pub(crate) fn shadowed_removals(
    installed: &PackageList,
    originals: &PackageList,
) -> (PackageList, String) {
    let removed: PackageList = originals
        .diff(installed)
        .into_iter()
        .filter(|p| installed.iter().any(|i| shadows(&i.name, &p.name)))
        .collect();
    let mut core = installed.clone();
    core.extend(&removed, false);
    let display = removed.to_string();
    (core, display)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ReleaseSeries;

    fn fixture_request() -> OwutRequest {
        let json = include_str!("../tests/owut.json");
        serde_json::from_str(json).expect("Failed to deserialize owut fixture")
    }

    #[test]
    fn test_owut_parse() {
        let req = fixture_request();
        assert_eq!(req.version, "SNAPSHOT");
        assert_eq!(req.branch.as_deref(), Some("SNAPSHOT"));
        assert_eq!(req.profile, "qemu-standard-pc-q35-ich9-2009");
        assert_eq!(
            req.system_board.board_name,
            "qemu-standard-pc-q35-ich9-2009"
        );
        assert_eq!(req.target(), Target::from("x86/64"));
        assert_eq!(req.rootfs_size_mb, Some(512));
        assert_eq!(req.packages.len(), 10);
        assert!(req.packages.contains_key("owut"));
    }

    #[test]
    fn test_owut_sparse_and_null_fields() {
        // Absent or null fields fall back to defaults; usable fields remain.
        for json in [
            r#"{"version": "24.10.2"}"#,
            r#"{"version": null, "profile": null, "target": null, "packages": null, "rootfs_size_mb": null, "system_board": null}"#,
            r#"{"version": "24.10.2", "packages": {"luci": "1.0"}}"#,
        ] {
            let req: OwutRequest =
                serde_json::from_str(json).expect("Sparse/null request should parse");
            assert!(req.package_names().to_string().is_empty() || !req.packages.is_empty());
            let _ = (req.target(), req.board_ids());
        }

        let req: OwutRequest = serde_json::from_str(r#"{"version": null}"#).unwrap();
        assert!(req.version.is_empty());
        assert!(req.branch.is_none());
        assert!(req.rootfs_size_mb.is_none());
    }

    #[test]
    fn test_owut_package_names_are_keys_only() {
        let req = fixture_request();
        let names = req.package_names();
        assert!(names.to_string().contains("luci"));
        assert!(names.to_string().contains("kmod-e1000e"));
        // Installed pins never leak into the builder package list.
        assert!(!names.to_string().contains("8.23.0"));
    }

    #[test]
    fn test_owut_rootfs_size_mb_shapes() {
        for (json, expected) in [
            (r#"{"rootfs_size_mb": 512}"#, Some(512)),
            (r#"{"rootfs_size_mb": "512"}"#, Some(512)),
            (r#"{"rootfs_size_mb": ""}"#, None),
            (r#"{"rootfs_size_mb": null}"#, None),
            (r#"{}"#, None),
        ] {
            let req: OwutRequest =
                serde_json::from_str(json).expect("Failed to parse rootfs_size_mb shape");
            assert_eq!(req.rootfs_size_mb, expected, "for {json}");
        }
    }

    #[test]
    fn test_owut_match_version() {
        let versions = vec![Version::from("25.12.6"), Version::from("24.10.2")];

        let mut req = fixture_request();
        req.version = "24.10.2".to_string();
        assert_eq!(
            req.match_version(&versions)
                .map(ToString::to_string)
                .as_deref(),
            Some("24.10.2")
        );

        // Falls back to `branch` when `version` matches nothing.
        req.version = "r38550".to_string();
        req.branch = Some("24.10.2".to_string());
        assert_eq!(
            req.match_version(&versions)
                .map(ToString::to_string)
                .as_deref(),
            Some("24.10.2")
        );

        // Falls back to the board release record last.
        req.branch = Some("r38550".to_string());
        req.system_board.release.version = "25.12.6".to_string();
        assert_eq!(
            req.match_version(&versions)
                .map(ToString::to_string)
                .as_deref(),
            Some("25.12.6")
        );

        req.system_board.release.version = "SNAPSHOT".to_string();
        assert!(req.match_version(&versions).is_none());
    }

    #[test]
    fn test_owut_target_falls_back_to_board_release() {
        let mut req = fixture_request();
        assert_eq!(req.target(), Target::from("x86/64"));

        req.target = String::new();
        assert_eq!(req.target(), Target::from("x86/64"));
    }

    fn x86_profiles() -> ProfileList {
        ProfileList::from(vec![
            Profile::new(
                ProfileId::from("generic"),
                Vec::new(),
                Target::from("x86/64"),
            ),
            Profile::new(
                ProfileId::from("some-nas"),
                Vec::new(),
                Target::from("x86/64"),
            ),
        ])
    }

    #[test]
    fn test_owut_resolve_profile() {
        let profiles = x86_profiles();

        // Exact board id wins, no fallback flag.
        let mut req = fixture_request();
        req.profile = "some-nas".to_string();
        let (id, _, mapped) = req
            .resolve_profile(&profiles, &Target::from("x86/64"))
            .expect("exact profile should resolve");
        assert_eq!(id.as_ref(), "some-nas");
        assert!(!mapped);

        // Board identity falls back to generic with the flag set.
        let req = fixture_request();
        let (id, _, mapped) = req
            .resolve_profile(&profiles, &Target::from("x86/64"))
            .expect("generic fallback should resolve");
        assert_eq!(id.as_ref(), "generic");
        assert!(mapped);
    }

    #[test]
    fn test_owut_resolve_profile_miss() {
        let profiles = ProfileList::from(vec![Profile::new(
            ProfileId::from("other"),
            Vec::new(),
            Target::from("ath79/generic"),
        )]);
        let req = fixture_request();
        assert!(
            req.resolve_profile(&profiles, &Target::from("x86/64"))
                .is_none()
        );
    }

    #[test]
    fn test_owut_request_version() {
        let mut req = fixture_request();
        assert_eq!(req.request_version(), "SNAPSHOT");

        req.version = String::new();
        assert_eq!(req.request_version(), "SNAPSHOT");

        req.branch = None;
        assert_eq!(req.request_version(), "SNAPSHOT");

        req.system_board.release.version = String::new();
        assert_eq!(req.request_version(), "");
    }

    #[test]
    fn test_owut_to_preset() {
        let mut req = fixture_request();
        req.version = "24.10.2".to_string();
        let target = Target::from("x86/64");
        let version = Version::from("24.10.2");
        let preset = req.to_preset(&ProfileId::from("generic"), &target, &version);
        assert_eq!(preset.release_series, ReleaseSeries::from("24.10"));
        assert_eq!(preset.target, target);
        assert_eq!(preset.profile_id.as_ref(), "generic");
        assert_eq!(preset.rootfs_size, Some(512));
        assert!(preset.packages.to_string().contains("owut"));
        assert!(preset.extra_image_name.is_none());

        // Series follows the resolved version even when the request's own
        // version string is empty or garbage, so no spurious warning.
        req.version = String::new();
        let preset = req.to_preset(&ProfileId::from("generic"), &target, &version);
        assert_eq!(preset.release_series, ReleaseSeries::from("24.10"));
        assert!(version.same_release_series(&preset.release_series));
    }

    #[test]
    fn test_owut_full_request_fixture() {
        let json = include_str!("../tests/owut-full.json");
        let req: OwutRequest =
            serde_json::from_str(json).expect("Failed to deserialize full fixture");
        assert_eq!(req.version, "SNAPSHOT");
        assert_eq!(req.request_version(), "SNAPSHOT");
        assert_eq!(req.target(), Target::from("x86/64"));
        assert_eq!(req.rootfs_size_mb, Some(512));
        assert_eq!(req.packages.len(), 100);

        // Versions stay pins; only names cross into the build.
        let names = req.package_names();
        for name in [
            "owut",
            "kernel",
            "kmod-e1000e",
            "luci-app-banip",
            "tailscale",
        ] {
            assert!(names.to_string().contains(name), "missing {name}");
        }
        assert!(!names.to_string().contains("6.18.64"));
    }

    #[test]
    fn test_shadowed_removals() {
        let installed = PackageList::from("dnsmasq-full ca-certificates luci nano");
        let originals = PackageList::from("dnsmasq ca-bundle luci netifd fstools");
        let (core, removed) = shadowed_removals(&installed, &originals);

        // Shadowed defaults are recorded (with minus signs for the build) …
        assert!(removed.contains("dnsmasq"));
        assert!(removed.contains("ca-bundle"));
        // … plain absences stay installed and unflagged.
        assert!(!removed.contains("netifd"));
        assert!(!removed.contains("fstools"));
        assert!(!removed.contains("luci"));

        let preview = core.to_string();
        assert!(preview.contains("-dnsmasq"));
        assert!(preview.contains("-ca-bundle"));
        assert!(preview.contains("nano"));
        assert!(!preview.contains("netifd"));
    }

    #[test]
    fn test_shadowed_removals_build_args() {
        use crate::builder::BuildArgs;

        // Mirrors get_build_command_preview: installed text extended with
        // the shadowed core, then packed into the make invocation.
        // "netbird" and "luci-app-netbird" stand in for custom-feed packages:
        // `owut list` omits those, so the JSON request (which carries them)
        // must stay the import format for them to survive.
        let installed =
            PackageList::from("dnsmasq-full ca-certificates luci nano netbird luci-app-netbird");
        let originals = PackageList::from("dnsmasq ca-bundle luci netifd fstools");
        let (core, _) = shadowed_removals(&installed, &originals);

        let mut packages = installed.clone();
        packages.extend(&core, false);
        let args: Vec<String> = BuildArgs {
            profile_id: ProfileId::from("generic"),
            packages,
            extra_image_name: None,
            rootfs_size: None,
            disabled_services: None,
            overlay_path: None,
        }
        .into();
        let packages_arg = args
            .iter()
            .find(|a| a.starts_with("PACKAGES="))
            .expect("PACKAGES arg missing");
        let tokens: Vec<&str> = packages_arg["PACKAGES=".len()..]
            .split_whitespace()
            .collect();

        // Shadowed defaults are uninstalled so their replacements can install.
        assert!(tokens.contains(&"-dnsmasq"));
        assert!(tokens.contains(&"-ca-bundle"));
        // Drift absences stay installed: no removal flags leak back in.
        assert!(!tokens.iter().any(|t| *t == "-netifd" || *t == "-fstools"));
        assert!(!tokens.contains(&"-luci"));
        // Installed packages still ride along enabled, including ones from
        // custom feeds that `owut list` would omit.
        assert!(tokens.contains(&"dnsmasq-full"));
        assert!(tokens.contains(&"nano"));
        assert!(tokens.contains(&"netbird"));
        assert!(tokens.contains(&"luci-app-netbird"));
        // An explicit `-nftables`-style removal from `owut list` has no
        // counterpart in the JSON request, so the stock default stays;
        // harmless, and co-installable (unlike the shadowed pair above).
        assert!(!tokens.iter().any(|t| *t == "-nftables"));
    }
}
