// Copyright (C) 2026 George Sapkin
//
// SPDX-License-Identifier: GPL-3.0-only

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::{Display, Formatter};
use std::ops::Deref;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::BuildData;
use crate::search::{SearchIndex, SearchIndexBuilder};

#[derive(Clone)]
pub struct ImageTag(String);

impl ImageTag {
    pub fn new(target: &Target, version: &Version, image_base: &str) -> Self {
        Self(format!("{image_base}:{}-{version}", target.to_slug()))
    }
}

impl AsRef<str> for ImageTag {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Deref for ImageTag {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Display for ImageTag {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<&ImageTag> for Option<String> {
    fn from(tag: &ImageTag) -> Self {
        Some(tag.0.clone())
    }
}

impl From<&str> for ImageTag {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

impl From<String> for ImageTag {
    fn from(s: String) -> Self {
        Self(s)
    }
}

#[derive(Deserialize)]
pub struct OpenWrtOverview {
    pub profiles: ProfileList,
}

#[derive(Deserialize)]
pub struct OpenWrtVersions {
    pub versions_list: Vec<Version>,
    #[serde(default)]
    pub stable_version: Option<String>,
    #[serde(default)]
    pub oldstable_version: Option<String>,
    #[serde(default)]
    pub upcoming_version: Option<String>,
}

impl OpenWrtVersions {
    /// Release series with rolling SNAPSHOT builds, derived from the
    /// stable/oldstable/upcoming pointers. Empty or missing entries are
    /// skipped; Docker tags alone never imply an available build.
    pub fn snapshot_series(&self) -> Vec<ReleaseSeries> {
        let mut series = Vec::new();
        for v in [
            &self.stable_version,
            &self.oldstable_version,
            &self.upcoming_version,
        ]
        .into_iter()
        .flatten()
        {
            if v.is_empty() {
                continue;
            }
            let s = ReleaseSeries::from(v.as_str());
            if s.major == 0 || series.contains(&s) {
                continue;
            }
            series.push(s);
        }
        series
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Package {
    pub name: String,
    pub enabled: bool,
}

impl Display for Package {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        if self.enabled {
            write!(f, "{}", self.name)
        } else {
            write!(f, "-{}", self.name)
        }
    }
}

impl From<String> for Package {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}

impl From<&str> for Package {
    fn from(s: &str) -> Self {
        if let Some(name) = s.strip_prefix('-') {
            Self {
                name: name.to_string(),
                enabled: false,
            }
        } else {
            Self {
                name: s.to_string(),
                enabled: true,
            }
        }
    }
}

impl Ord for Package {
    fn cmp(&self, other: &Self) -> Ordering {
        // Sort by enabled (true first), then by name
        self.enabled
            .cmp(&other.enabled)
            .reverse()
            .then_with(|| self.name.cmp(&other.name))
    }
}

impl PartialOrd for Package {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "String", into = "String")]
pub struct PackageList(BTreeSet<Package>);

impl PackageList {
    /// Get all packages in self that are not mentioned in other. Ignores enabled state.
    pub fn diff(&self, other: &PackageList) -> PackageList {
        let other_names: HashSet<_> = other.iter().map(|p| p.name.as_str()).collect();
        self.iter()
            .filter(|p| !other_names.contains(p.name.as_str()))
            .cloned()
            .collect()
    }

    /// Extends self with packages from other. Overrides enabled state.
    pub fn extend(&mut self, other: &PackageList, enabled: bool) {
        let self_names: HashSet<&str> = self.iter().map(|p| p.name.as_str()).collect();
        let extras: Vec<Package> = other
            .iter()
            .filter(|p| !self_names.contains(p.name.as_str()))
            .map(|p| Package {
                name: p.name.clone(),
                enabled,
            })
            .collect();
        self.0.extend(extras);
    }
}

impl Deref for PackageList {
    type Target = BTreeSet<Package>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Display for PackageList {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        for (i, package) in self.iter().enumerate() {
            if i > 0 {
                write!(f, " ")?;
            }
            write!(f, "{package}")?;
        }
        Ok(())
    }
}

impl FromIterator<Package> for PackageList {
    fn from_iter<I: IntoIterator<Item = Package>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<Vec<_>>())
    }
}

impl From<Vec<Package>> for PackageList {
    fn from(v: Vec<Package>) -> Self {
        Self(v.into_iter().collect())
    }
}

impl From<&str> for PackageList {
    fn from(s: &str) -> Self {
        s.split_whitespace().map(Package::from).collect()
    }
}

impl From<String> for PackageList {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}

impl From<PackageList> for String {
    fn from(list: PackageList) -> Self {
        list.to_string()
    }
}

impl IntoIterator for PackageList {
    type Item = Package;
    type IntoIter = std::collections::btree_set::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'iter> IntoIterator for &'iter PackageList {
    type Item = &'iter Package;
    type IntoIter = std::collections::btree_set::Iter<'iter, Package>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Preset {
    pub release_series: ReleaseSeries,
    #[serde(default)]
    pub snapshot: bool,
    pub target: Target,
    pub profile_id: ProfileId,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub extra_image_name: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "deserialize_u32_or_string"
    )]
    pub rootfs_size: Option<u32>,
    pub packages: PackageList,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub disabled_services: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub overlay_path: Option<PathBuf>,
}

impl From<BuildData> for Preset {
    fn from(data: BuildData) -> Self {
        let version = Version::from(data.version.as_str());
        Self {
            release_series: ReleaseSeries::from(&version),
            snapshot: version.snapshot,
            target: data.target.as_str().into(),
            profile_id: data.profile_id.as_str().into(),
            extra_image_name: (!data.extra_image_name.is_empty())
                .then(|| data.extra_image_name.to_string()),
            rootfs_size: {
                let size = data.rootfs_size.cast_unsigned();
                (size > 0).then_some(size)
            },
            packages: data.packages.as_str().into(),
            disabled_services: (!data.disabled_services.is_empty())
                .then(|| data.disabled_services.to_string()),
            overlay_path: (!data.overlay_path.is_empty())
                .then(|| data.overlay_path.as_str().into()),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ProfileId(String);

impl AsRef<str> for ProfileId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Deref for ProfileId {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Display for ProfileId {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<&str> for ProfileId {
    fn from(s: &str) -> Self {
        Self(s.replace(',', "_"))
    }
}

impl From<String> for ProfileId {
    fn from(s: String) -> Self {
        Self(s.replace(',', "_"))
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct Profile {
    pub id: ProfileId,
    pub titles: Vec<ProfileTitle>,
    pub target: Target,
}

impl Profile {
    pub fn new(id: ProfileId, titles: Vec<ProfileTitle>, target: Target) -> Self {
        Self { id, titles, target }
    }

    pub fn format_all_models(&self) -> String {
        self.titles
            .iter()
            .map(ToString::to_string)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" / ")
    }

    pub fn format_display_names(&self) -> Vec<String> {
        self.titles
            .iter()
            .map(|t| format!("{t} ({})", self.id))
            .collect()
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(from = "Vec<Profile>", into = "Vec<Profile>")]
pub struct ProfileList {
    profiles: Vec<Profile>,

    #[serde(skip)]
    id_target_index: HashMap<(ProfileId, Target), u32>,

    #[serde(skip)]
    name_index: HashMap<String, u32>,

    #[serde(skip)]
    search_index: SearchIndex,
}

impl ProfileList {
    /// Filters profiles based on a query string. Uses a Trie to find matches by
    /// prefix in sub-linear time.
    pub fn filter(&self, query: &str) -> Vec<String> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }

        let mut tokens = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty());
        let Some(first) = tokens.next() else {
            return Vec::new();
        };

        let mut results: Vec<_> = tokens
            .fold(self.search_index.search(first), |mut acc, token| {
                if !acc.is_empty() {
                    acc.retain(|i| self.search_index.search(token).contains(i));
                }
                acc
            })
            .into_iter()
            .filter_map(|idx| self.profiles.get(idx as usize))
            .flat_map(Profile::format_display_names)
            .collect();

        results.sort_unstable();
        results
    }

    /// Finds a profile by its exact display name.
    pub fn find_by_display_name(&self, name: &str) -> Option<&Profile> {
        let name = name.trim().to_lowercase();
        self.name_index
            .get(&name)
            .and_then(|&idx| self.profiles.get(idx as usize))
    }

    /// Finds a profile by its ID and target.
    pub fn find_by_id_and_target(&self, id: &ProfileId, target: &Target) -> Option<&Profile> {
        self.id_target_index
            .get(&(id.clone(), target.clone()))
            .and_then(|&idx| self.profiles.get(idx as usize))
    }
}

impl Deref for ProfileList {
    type Target = Vec<Profile>;

    fn deref(&self) -> &Self::Target {
        &self.profiles
    }
}

#[allow(clippy::cast_possible_truncation)]
impl From<Vec<Profile>> for ProfileList {
    fn from(mut profiles: Vec<Profile>) -> Self {
        profiles.sort_unstable_by(|a, b| a.id.cmp(&b.id));

        let mut id_target_index = HashMap::with_capacity(profiles.len());
        let mut name_index = HashMap::with_capacity(profiles.len());
        let mut search_builder = SearchIndexBuilder::default();

        for (idx, p) in profiles.iter().enumerate() {
            let idx = idx as u32;

            let mut add_tokens = |text: &str| {
                text.split(|c: char| !c.is_alphanumeric())
                    .filter(|s| !s.is_empty())
                    .for_each(|token| search_builder.insert(&token.to_lowercase(), idx));
            };

            add_tokens(p.id.as_ref());

            // Index title components by flattening the Options into an iterator
            for title in &p.titles {
                if let Some(title) = &title.title {
                    add_tokens(title);
                }

                if let Some(vendor) = &title.vendor {
                    add_tokens(vendor);
                }

                if let Some(model) = &title.model {
                    add_tokens(model);
                }

                if let Some(variant) = &title.variant {
                    add_tokens(variant);
                }
            }

            id_target_index.insert((p.id.clone(), p.target.clone()), idx);
            p.format_display_names().into_iter().for_each(|name| {
                name_index.insert(name.to_lowercase(), idx);
            });
        }

        let search_index = search_builder.build();

        id_target_index.shrink_to_fit();
        name_index.shrink_to_fit();
        profiles.shrink_to_fit();

        Self {
            profiles,
            id_target_index,
            name_index,
            search_index,
        }
    }
}

impl From<ProfileList> for Vec<Profile> {
    fn from(list: ProfileList) -> Self {
        list.profiles
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProfileTitle {
    pub model: Option<String>,
    pub vendor: Option<String>,
    pub variant: Option<String>,
    pub title: Option<String>,
}

impl Display for ProfileTitle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        if let Some(full_title) = &self.title {
            return write!(f, "{full_title}");
        }
        let vendor = self.vendor.as_deref().unwrap_or("").trim();
        let model = self.model.as_deref().unwrap_or("").trim();
        let mut s = format!("{vendor} {model}").trim().to_owned();

        if let Some(variant) = self.variant.as_deref()
            && !variant.is_empty()
        {
            s = format!("{s} {variant}");
        }

        write!(f, "{s}")
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "String", into = "String")]
pub struct ReleaseSeries {
    pub major: u8,
    pub minor: u8,
}

impl Display for ReleaseSeries {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        if self.major == 0 && self.minor == 0 {
            write!(f, "SNAPSHOT")
        } else {
            write!(f, "{}.{:02}", self.major, self.minor)
        }
    }
}

impl From<String> for ReleaseSeries {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}

impl From<&str> for ReleaseSeries {
    fn from(s: &str) -> Self {
        let parts: Vec<&str> = s.split('.').collect();
        let major = parts
            .first()
            .and_then(|v| v.parse().ok())
            .unwrap_or_default();
        let minor = parts
            .get(1)
            .and_then(|v| v.parse().ok())
            .unwrap_or_default();
        Self { major, minor }
    }
}

impl From<ReleaseSeries> for String {
    fn from(rs: ReleaseSeries) -> String {
        rs.to_string()
    }
}

impl From<Version> for ReleaseSeries {
    fn from(v: Version) -> Self {
        Self::from(&v)
    }
}

impl From<&Version> for ReleaseSeries {
    fn from(v: &Version) -> Self {
        Self {
            major: v.major,
            minor: v.minor,
        }
    }
}

impl Version {
    /// The rolling branch-snapshot build tracking `series`
    /// (e.g. `25.12-SNAPSHOT`, or bare `SNAPSHOT` for `0.0`).
    /// A release series carries no patch/rc detail, so the branch snapshot
    /// is the only `Version` a series maps to in the snapshot pipeline.
    /// Verified live: stable (`25.12`) and oldstable (`24.10`) both publish
    /// `releases/<series>-SNAPSHOT` overviews; empty series are skipped.
    pub fn branch_snapshot(series: &ReleaseSeries) -> Self {
        if series.major == 0 && series.minor == 0 {
            Self::main_snapshot()
        } else {
            Self {
                major: series.major,
                minor: series.minor,
                patch: 0,
                rc: None,
                snapshot: true,
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(from = "String", into = "String")]
pub struct Target {
    pub target: String,
    pub subtarget: String,
}

impl Target {
    pub fn to_path(&self) -> PathBuf {
        let mut p = PathBuf::new();
        p.push(&self.target);
        p.push(&self.subtarget);
        p
    }

    pub fn to_slug(&self) -> String {
        format!("{}-{}", self.target, self.subtarget)
    }
}

impl Display for Target {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        if self.subtarget.is_empty() {
            write!(f, "{}", self.target)
        } else {
            write!(f, "{}/{}", self.target, self.subtarget)
        }
    }
}

impl From<Target> for String {
    fn from(t: Target) -> Self {
        t.to_string()
    }
}

impl From<String> for Target {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}

impl From<&str> for Target {
    fn from(s: &str) -> Self {
        let parts: Vec<&str> = s.split('/').collect();
        Self {
            target: parts.first().copied().unwrap_or_default().to_string(),
            subtarget: parts.get(1).copied().unwrap_or_default().to_string(),
        }
    }
}

/// Splits `target-slug-version` (the part after `:` in an image tag) at the
/// version boundary: scans `-` runs left to right and takes the first suffix
/// that reads back as a version. The first hit is the longest version suffix,
/// so `25.12-SNAPSHOT` wins over bare `SNAPSHOT`.
fn split_target_version(stripped: &str) -> Option<(&str, Version)> {
    stripped.match_indices('-').find_map(|(i, _)| {
        let suffix = &stripped[i + 1..];
        let version = Version::from(suffix);
        version
            .to_string()
            .eq_ignore_ascii_case(suffix)
            .then(|| (&stripped[..i], version))
    })
}

impl TryFrom<&ImageTag> for Target {
    type Error = &'static str;

    fn try_from(tag: &ImageTag) -> Result<Self, Self::Error> {
        let Some((_, stripped)) = tag.0.split_once(':') else {
            return Err("invalid tag format");
        };
        let Some((target_slug, _)) = split_target_version(stripped) else {
            return Err("could not parse target and version");
        };

        Ok(Target::from(target_slug.replace('-', "/").as_str()))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "String")]
pub struct Version {
    pub major: u8,
    pub minor: u8,
    pub patch: u8,
    pub rc: Option<u8>,
    pub snapshot: bool,
}

impl Version {
    pub fn to_release_series(&self) -> ReleaseSeries {
        ReleaseSeries::from(self)
    }

    pub fn same_release_series(&self, other: &ReleaseSeries) -> bool {
        &self.to_release_series() == other
    }

    pub fn main_snapshot() -> Self {
        Self {
            major: 0,
            minor: 0,
            patch: 0,
            rc: None,
            snapshot: true,
        }
    }

    pub fn is_main_snapshot(&self) -> bool {
        self.snapshot && self.major == 0 && self.minor == 0
    }

    pub fn uses_apk(&self) -> bool {
        self.major >= 25 || self.is_main_snapshot()
    }
}

impl Display for Version {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        if self.snapshot {
            if self.is_main_snapshot() {
                return write!(f, "SNAPSHOT");
            }
            return write!(f, "{}.{:02}-SNAPSHOT", self.major, self.minor);
        }
        write!(f, "{}.{:02}.{}", self.major, self.minor, self.patch)?;
        if let Some(rc) = self.rc {
            write!(f, "-rc{rc}")?;
        }
        Ok(())
    }
}

impl From<String> for Version {
    fn from(s: String) -> Self {
        Self::from(s.as_str())
    }
}

impl From<&str> for Version {
    fn from(s: &str) -> Self {
        if s.eq_ignore_ascii_case("SNAPSHOT") {
            return Self::main_snapshot();
        }

        if let Some(series) = s
            .strip_suffix("-SNAPSHOT")
            .or_else(|| s.strip_suffix("-snapshot"))
        {
            let parts: Vec<&str> = series.split('.').collect();
            return Self {
                major: parts
                    .first()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_default(),
                minor: parts
                    .get(1)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_default(),
                patch: 0,
                rc: None,
                snapshot: true,
            };
        }

        let parts: Vec<&str> = s.split('.').collect();
        let major = parts
            .first()
            .and_then(|v| v.parse().ok())
            .unwrap_or_default();
        let minor = parts
            .get(1)
            .and_then(|v| v.parse().ok())
            .unwrap_or_default();
        let last = parts.get(2).unwrap_or(&"");

        let (patch, rc) = if let Some((p_str, rc_str)) = last.split_once("-rc") {
            (p_str.parse().unwrap_or_default(), rc_str.parse().ok())
        } else {
            (last.parse().unwrap_or_default(), None)
        };

        Self {
            major,
            minor,
            patch,
            rc,
            snapshot: false,
        }
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.is_main_snapshot(), other.is_main_snapshot()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => self
                .major
                .cmp(&other.major)
                .then(self.minor.cmp(&other.minor))
                .then(self.snapshot.cmp(&other.snapshot))
                .then(self.patch.cmp(&other.patch))
                .then(match (self.rc, other.rc) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                    (Some(a), Some(b)) => a.cmp(&b),
                }),
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl TryFrom<&ImageTag> for Version {
    type Error = &'static str;

    fn try_from(tag: &ImageTag) -> Result<Self, Self::Error> {
        let Some((_, stripped)) = tag.0.split_once(':') else {
            return Err("invalid tag format");
        };
        let Some((_, version)) = split_target_version(stripped) else {
            return Err("could not parse target and version");
        };

        Ok(version)
    }
}

fn deserialize_u32_or_string<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum U32OrString {
        String(String),
        U32(u32),
    }

    match U32OrString::deserialize(deserializer)? {
        U32OrString::U32(v) => Ok((v > 0).then_some(v)),
        U32OrString::String(s) if s.is_empty() => Ok(None),
        U32OrString::String(s) => s
            .parse::<u32>()
            .map(|v| (v > 0).then_some(v))
            .map_err(serde::de::Error::custom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profile_id_normalization() {
        let cases = [
            ("zyxel,ex5601-t0-ubootmod", "zyxel_ex5601-t0-ubootmod"),
            ("zyxel_ex5601-t0-ubootmod", "zyxel_ex5601-t0-ubootmod"),
        ];
        for (input, expected) in cases {
            assert_eq!(ProfileId::from(input).0, expected);
        }
    }

    #[test]
    fn test_version_parsing_and_display() {
        let cases = [
            ("23.05.2", 23, 5, 2, None),
            ("23.05.0-rc3", 23, 5, 0, Some(3)),
            ("21.02.0-rc1", 21, 2, 0, Some(1)),
            ("25.12.0-rc12", 25, 12, 0, Some(12)),
            ("19.07.10", 19, 7, 10, None),
            ("0.00.0", 0, 0, 0, None),
        ];

        for (input, major, minor, patch, rc) in cases {
            let v = Version::from(input);
            assert_eq!(v.major, major);
            assert_eq!(v.minor, minor);
            assert_eq!(v.patch, patch);
            assert_eq!(v.rc, rc);
            assert_eq!(v.to_string(), input);
        }
    }

    #[test]
    fn test_snapshot_version_parsing_and_display() {
        let v = Version::from("SNAPSHOT");
        assert!(v.snapshot && v.is_main_snapshot());
        assert_eq!(v.to_string(), "SNAPSHOT");

        let v = Version::from("snapshot");
        assert!(v.is_main_snapshot());
        assert_eq!(v.to_string(), "SNAPSHOT");

        let v = Version::from("25.12-SNAPSHOT");
        assert!(v.snapshot && !v.is_main_snapshot());
        assert_eq!((v.major, v.minor, v.patch), (25, 12, 0));
        assert_eq!(v.rc, None);
        assert_eq!(v.to_string(), "25.12-SNAPSHOT");
    }

    #[test]
    fn test_snapshot_version_ordering() {
        let snap = Version::from("SNAPSHOT");
        let branch = Version::from("25.12-SNAPSHOT");
        let rel = Version::from("25.12.6");
        let rc = Version::from("25.12.0-rc1");
        let next = Version::from("26.1.0");

        assert!(rc < branch);
        assert!(rel < branch);
        assert!(branch < snap);
        assert!(rel < snap);
        assert!(branch < next);
        assert_eq!(snap, Version::from("snapshot"));
    }

    #[test]
    fn test_snapshot_tag_conversions() {
        for (tag, target, version) in [
            ("openwrt/imagebuilder:x86-64-SNAPSHOT", "x86/64", "SNAPSHOT"),
            (
                "openwrt/imagebuilder:x86-64-25.12-SNAPSHOT",
                "x86/64",
                "25.12-SNAPSHOT",
            ),
            (
                "openwrt/imagebuilder:ramips-mt7621-24.10-SNAPSHOT",
                "ramips/mt7621",
                "24.10-SNAPSHOT",
            ),
        ] {
            let tag = ImageTag::from(tag);
            assert_eq!(Target::try_from(&tag).unwrap().to_string(), target);
            assert_eq!(Version::try_from(&tag).unwrap().to_string(), version);
        }
    }

    #[test]
    fn test_snapshot_series_derivation() {
        let versions_json = include_str!("../tests/versions.json");
        let versions: OpenWrtVersions =
            serde_json::from_str(versions_json).expect("Failed to deserialize versions fixture");
        assert_eq!(
            versions.snapshot_series(),
            vec![ReleaseSeries::from("25.12"), ReleaseSeries::from("24.10")]
        );

        let sparse = OpenWrtVersions {
            versions_list: Vec::new(),
            stable_version: None,
            oldstable_version: Some(String::new()),
            upcoming_version: Some("bogus".to_string()),
        };
        assert!(sparse.snapshot_series().is_empty());
    }

    #[test]
    fn test_branch_snapshot() {
        let series = ReleaseSeries::from("25.12");
        let snapshot = Version::branch_snapshot(&series);
        assert!(snapshot.snapshot && !snapshot.is_main_snapshot());
        assert_eq!(snapshot.to_string(), "25.12-SNAPSHOT");

        let main = Version::branch_snapshot(&ReleaseSeries { major: 0, minor: 0 });
        assert!(main.is_main_snapshot());
        assert_eq!(main.to_string(), "SNAPSHOT");
    }

    #[test]
    fn test_preset_snapshot_round_trip() {
        let preset = Preset {
            release_series: ReleaseSeries::from("25.12"),
            target: Target::from("x86/64"),
            profile_id: ProfileId::from("generic"),
            extra_image_name: None,
            rootfs_size: None,
            packages: PackageList::from("luci"),
            disabled_services: None,
            overlay_path: None,
            snapshot: true,
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains("\"snapshot\":true"));
        let back: Preset = serde_json::from_str(&json).unwrap();
        assert_eq!(preset, back);

        let legacy = r#"{"release_series":"25.12","target":"x86/64","profile_id":"generic","packages":"luci"}"#;
        let back: Preset = serde_json::from_str(legacy).unwrap();
        assert!(!back.snapshot);
    }

    #[test]
    fn test_version_ordering() {
        let v1 = Version::from("23.05.0-rc1");
        let v2 = Version::from("23.05.0-rc2");
        let v3 = Version::from("23.05.0");
        let v4 = Version::from("23.05.1");
        let v5 = Version::from("24.10.0");

        assert!(v1 < v2);
        assert!(v2 < v3);
        assert!(v3 < v4);
        assert!(v4 < v5);
    }

    #[test]
    fn test_target_logic() {
        let t = Target::from("ath79/generic");
        assert_eq!(t.target, "ath79");
        assert_eq!(t.subtarget, "generic");
        assert_eq!(t.to_slug(), "ath79-generic");
        assert_eq!(t.to_path(), PathBuf::from("ath79").join("generic"));

        let t2 = Target::from("realtek/rtl931x_nand");
        assert_eq!(t2.to_slug(), "realtek-rtl931x_nand");
    }

    #[test]
    fn test_image_tag_conversions() {
        let tag = ImageTag("openwrt/imagebuilder:ramips-mt7621-23.05.2".to_string());
        let t = Target::try_from(&tag).expect("Failed to parse target from tag");
        let v = Version::try_from(&tag).expect("Failed to parse version from tag");
        assert_eq!(t.to_string(), "ramips/mt7621");
        assert_eq!(v.to_string(), "23.05.2");

        let tag = ImageTag("base:x86-64-21.02.0-rc1".to_string());
        let t = Target::try_from(&tag).unwrap();
        let v = Version::try_from(&tag).unwrap();
        assert_eq!(t.to_string(), "x86/64");
        assert_eq!(v.to_string(), "21.02.0-rc1");
    }

    #[test]
    fn test_profile_title_formatting() {
        let pt1 = ProfileTitle {
            model: Some("C200".into()),
            vendor: Some("Ctera".into()),
            variant: Some("V1".into()),
            title: None,
        };
        assert_eq!(pt1.to_string(), "Ctera C200 V1");

        let pt2 = ProfileTitle {
            model: Some("LoongArch64".into()),
            vendor: Some("Generic".into()),
            variant: None,
            title: None,
        };
        assert_eq!(pt2.to_string(), "Generic LoongArch64");

        let pt3 = ProfileTitle {
            model: None,
            vendor: None,
            variant: None,
            title: Some("Generic EFI Boot".into()),
        };
        assert_eq!(pt3.to_string(), "Generic EFI Boot");
    }

    #[test]
    fn test_profile_filtering_and_find() {
        let profiles = vec![
            Profile::new(
                "zyxel_ex5601-t0-ubootmod".into(),
                vec![
                    ProfileTitle {
                        model: Some("EX5601-T0".into()),
                        vendor: Some("Zyxel".into()),
                        variant: Some("(OpenWrt U-Boot layout)".into()),
                        title: None,
                    },
                    ProfileTitle {
                        model: Some("EX5601-T1".into()),
                        vendor: Some("Zyxel".into()),
                        variant: None,
                        title: None,
                    },
                    ProfileTitle {
                        model: Some("T-56".into()),
                        vendor: Some("Zyxel".into()),
                        variant: None,
                        title: None,
                    },
                ],
                Target::from("mediatek/filogic"),
            ),
            Profile::new(
                "generic".into(),
                vec![ProfileTitle {
                    model: Some("x86/64".into()),
                    vendor: Some("Generic".into()),
                    variant: None,
                    title: Some("Generic thing".into()),
                }],
                Target::from("x86/64"),
            ),
        ];

        let profiles = ProfileList::from(profiles);

        // Profiles are sorted by ID: "generic" comes before "zyxel..."
        let p1 = &profiles[1];
        assert_eq!(
            p1.format_display_names(),
            vec![
                "Zyxel EX5601-T0 (OpenWrt U-Boot layout) (zyxel_ex5601-t0-ubootmod)".to_string(),
                "Zyxel EX5601-T1 (zyxel_ex5601-t0-ubootmod)".to_string(),
                "Zyxel T-56 (zyxel_ex5601-t0-ubootmod)".to_string()
            ]
        );
        assert_eq!(
            p1.format_all_models(),
            "Zyxel EX5601-T0 (OpenWrt U-Boot layout) / Zyxel EX5601-T1 / Zyxel T-56"
        );

        let p2 = &profiles[0];
        assert_eq!(
            p2.format_display_names(),
            vec!["Generic thing (generic)".to_string()]
        );
        assert_eq!(p2.format_all_models(), "Generic thing");

        // Test filter with prefixes of tokens
        assert_eq!(profiles.filter("zyxel_ex5601-t0-ubootmod").len(), 3);
        assert_eq!(profiles.filter("zyxel").len(), 3);
        assert_eq!(profiles.filter("zyx").len(), 3);
        assert_eq!(profiles.filter("generic").len(), 1);
        assert_eq!(profiles.filter("thin").len(), 1);
        assert_eq!(profiles.filter("EX5601-T0").len(), 3);
        assert_eq!(profiles.filter("ubootmod").len(), 3);
        assert_eq!(profiles.filter("nomatch").len(), 0);

        // Test filter with multiple tokens (space-separated)
        assert_eq!(profiles.filter("zyxel ex5601").len(), 3);
        assert_eq!(profiles.filter("zyxel t-56").len(), 3);
        assert_eq!(profiles.filter("zyx t").len(), 3);
        assert_eq!(profiles.filter("zyx uboot").len(), 3);
        assert_eq!(profiles.filter("generic thing").len(), 1);
        assert_eq!(profiles.filter("gen t").len(), 1);

        // Test find_by_display_name (this logic is separate from Trie filter)
        let display_name = "Zyxel EX5601-T0 (OpenWrt U-Boot layout) (zyxel_ex5601-t0-ubootmod)";
        let found = profiles.find_by_display_name(display_name);
        assert!(found.is_some());
        assert_eq!(found.unwrap().id.0, "zyxel_ex5601-t0-ubootmod");

        let display_name_generic = "Generic thing (generic)";
        let found_generic = profiles.find_by_display_name(display_name_generic);
        assert!(found_generic.is_some());
        assert_eq!(found_generic.unwrap().id.0, "generic");
    }

    #[test]
    fn test_release_series_parsing() {
        let rs = ReleaseSeries::from("23.05.2");
        assert_eq!(rs.major, 23);
        assert_eq!(rs.minor, 5);
        assert_eq!(rs.to_string(), "23.05");

        let rs_rc = ReleaseSeries::from("25.12.0-rc5");
        assert_eq!(rs_rc.major, 25);
        assert_eq!(rs_rc.minor, 12);
    }

    #[test]
    fn test_preset_serialization() {
        let preset = Preset {
            release_series: ReleaseSeries {
                major: 23,
                minor: 5,
            },
            snapshot: false,
            target: "ath79/generic".into(),
            profile_id: "id".into(),
            extra_image_name: Some("openssl".into()),
            rootfs_size: Some(5000),
            packages: "luci".into(),
            disabled_services: Some("dnsmasq".into()),
            overlay_path: Some("/path/to/overlay".into()),
        };

        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains("\"release_series\":\"23.05\""));
        assert!(json.contains("\"extra_image_name\":\"openssl\""));
        assert!(json.contains("\"packages\":\"luci\""));
        assert!(json.contains("\"rootfs_size\":5000"));

        let deserialized: Preset = serde_json::from_str(&json).unwrap();
        assert_eq!(preset, deserialized);
    }

    #[test]
    fn test_preset_serialization_skips() {
        let preset = Preset {
            release_series: ReleaseSeries {
                major: 23,
                minor: 5,
            },
            snapshot: false,
            target: "ath79/generic".into(),
            profile_id: "id".into(),
            extra_image_name: None,
            rootfs_size: None,
            packages: "luci".into(),
            disabled_services: None,
            overlay_path: None,
        };

        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains("\"release_series\":\"23.05\""));
        assert!(json.contains("\"packages\":\"luci\""));

        assert!(!json.contains("extra_image_name"));
        assert!(!json.contains("disabled_services"));
        assert!(!json.contains("overlay_path"));
        assert!(!json.contains("rootfs_size"));

        let deserialized: Preset = serde_json::from_str(&json).unwrap();
        assert_eq!(preset, deserialized);
    }

    #[test]
    fn test_version_deserialization() {
        let versions_json = include_str!("../tests/versions.json");
        let versions: OpenWrtVersions =
            serde_json::from_str(versions_json).expect("Failed to deserialize versions fixture");
        assert!(!versions.versions_list.is_empty());

        let first = &versions.versions_list[0];
        assert_eq!(first.to_string(), "25.12.2");

        let rc_version = &versions.versions_list[2];
        assert_eq!(rc_version.to_string(), "25.12.0-rc5");
        assert_eq!(rc_version.rc, Some(5));
    }

    #[test]
    fn test_overview_deserialization() {
        let overview_json = include_str!("../tests/overview.json");
        let overview: OpenWrtOverview =
            serde_json::from_str(overview_json).expect("Failed to deserialize overview fixture");
        assert_eq!(overview.profiles.len(), 3);

        let multitle_profile = overview
            .profiles
            .iter()
            .find(|p| p.id.0 == "zyxel_ex5601-t0-ubootmod")
            .unwrap();
        assert_eq!(multitle_profile.titles.len(), 3);
        assert_eq!(
            multitle_profile.format_all_models(),
            "Zyxel EX5601-T0 (OpenWrt U-Boot layout) / Zyxel EX5601-T1 / Zyxel T-56"
        );

        let multitle_profile = overview
            .profiles
            .iter()
            .find(|p| p.id.0 == "generic")
            .unwrap();
        assert_eq!(multitle_profile.titles.len(), 1);
        assert_eq!(multitle_profile.format_all_models(), "Generic EFI Boot");
    }

    #[test]
    fn test_deserialize_u32_or_string_logic() {
        #[derive(Debug, Deserialize, PartialEq)]
        struct Wrapper {
            #[serde(deserialize_with = "deserialize_u32_or_string")]
            val: Option<u32>,
        }

        let cases = [
            (r#"{"val": 5000}"#, Some(5000)),
            (r#"{"val": "5000"}"#, Some(5000)),
            (r#"{"val": ""}"#, None),
        ];

        for (json, expected) in cases {
            let w: Wrapper = serde_json::from_str(json).unwrap();
            assert_eq!(w.val, expected);
        }
    }

    #[test]
    fn test_package_display() {
        let p1 = Package {
            name: "luci".into(),
            enabled: true,
        };
        let p2 = Package {
            name: "dnsmasq".into(),
            enabled: false,
        };
        assert_eq!(p1.to_string(), "luci");
        assert_eq!(p2.to_string(), "-dnsmasq");
    }

    #[test]
    fn test_package_list_display() {
        let list = PackageList::from(vec![
            Package {
                name: "pkg1".into(),
                enabled: true,
            },
            Package {
                name: "pkg2".into(),
                enabled: false,
            },
            Package {
                name: "pkg3".into(),
                enabled: true,
            },
        ]);
        assert_eq!(list.to_string(), "pkg1 pkg3 -pkg2");
    }

    #[test]
    fn test_package_list_from_str() {
        let input = "  pkg1   -pkg2  pkg3  ";
        let list = PackageList::from(input);
        assert_eq!(list.len(), 3);

        let mut iter = list.iter();
        let pkg1 = iter.next().unwrap();
        let pkg2 = iter.next().unwrap();
        let pkg3 = iter.next().unwrap();

        assert_eq!(pkg1.name, "pkg1");
        assert!(pkg1.enabled);

        assert_eq!(pkg2.name, "pkg3");
        assert!(pkg2.enabled);

        assert_eq!(pkg3.name, "pkg2");
        assert!(!pkg3.enabled);

        assert_eq!(list.to_string(), "pkg1 pkg3 -pkg2");
    }

    #[test]
    fn test_package_conversions() {
        let p1 = Package::from("abc");
        assert_eq!(p1.name, "abc");
        assert!(p1.enabled);

        let p2 = Package::from("def".to_string());
        assert_eq!(p2.name, "def");
        assert!(p2.enabled);
    }

    #[test]
    fn test_package_list_default() {
        let list = PackageList::default();
        assert!(list.is_empty());
    }

    #[test]
    fn test_package_list_diff() {
        let left = PackageList::from("pkg1 pkg2 pkg3");
        let right = PackageList::from("pkg2 pkg4");

        let diff = left.diff(&right);

        // pkg1 and pkg3 should remain from list1
        assert_eq!(diff.len(), 2);
        assert_eq!(diff.to_string(), "pkg1 pkg3");

        let empty = PackageList::default();
        assert_eq!(left.diff(&empty).to_string(), "pkg1 pkg2 pkg3");
        assert_eq!(empty.diff(&left).to_string(), "");

        // Test ignoring enabled state in both lists
        let left = PackageList::from("pkg1 -pkg2");
        let right = PackageList::from("pkg2 pkg5");
        let diff = left.diff(&right);

        // pkg2 is removed even if disabled in list3 or enabled in list4
        assert_eq!(diff.to_string(), "pkg1");
    }

    #[test]
    fn test_package_list_extend_enabled() {
        let mut left = PackageList::from("pkg1 -pkg2");
        let right = PackageList::from("pkg2 pkg3");

        left.extend(&right, true);
        assert_eq!(left.len(), 3);

        let p1 = left.iter().find(|p| p.name == "pkg1").unwrap();
        let p2 = left.iter().find(|p| p.name == "pkg2").unwrap();
        let p3 = left.iter().find(|p| p.name == "pkg3").unwrap();

        assert!(p1.enabled);
        assert!(!p2.enabled);
        assert!(p3.enabled);

        let mut left: PackageList = "pkg1 pkg3".into();
        let right: PackageList = "pkg1 pkg2 pkg3".into();
        left.extend(&right, true);

        let p1 = left.iter().find(|p| p.name == "pkg1").unwrap();
        let p2 = left.iter().find(|p| p.name == "pkg2").unwrap();
        let p3 = left.iter().find(|p| p.name == "pkg3").unwrap();

        assert!(p1.enabled);
        assert!(p2.enabled);
        assert!(p3.enabled);
    }

    #[test]
    fn test_package_list_extend_disabled() {
        let mut left = PackageList::from("pkg1 -pkg2");
        let right = PackageList::from("pkg2 pkg3");

        left.extend(&right, false);
        assert_eq!(left.len(), 3);

        let p1 = left.iter().find(|p| p.name == "pkg1").unwrap();
        let p2 = left.iter().find(|p| p.name == "pkg2").unwrap();
        let p3 = left.iter().find(|p| p.name == "pkg3").unwrap();

        assert!(p1.enabled);
        assert!(!p2.enabled);
        assert!(!p3.enabled);

        let mut left: PackageList = "pkg1 pkg3".into();
        let right: PackageList = "pkg1 pkg2 pkg3".into();
        left.extend(&right, false);

        let p1 = left.iter().find(|p| p.name == "pkg1").unwrap();
        let p2 = left.iter().find(|p| p.name == "pkg2").unwrap();
        let p3 = left.iter().find(|p| p.name == "pkg3").unwrap();

        assert!(p1.enabled);
        assert!(!p2.enabled);
        assert!(p3.enabled);
    }

    #[test]
    fn test_package_list_conversions() {
        let s = "pkg1 -pkg2".to_string();
        let list = PackageList::from(s);
        assert_eq!(list.to_string(), "pkg1 -pkg2");

        let s2: String = list.into();
        assert_eq!(s2, "pkg1 -pkg2");
    }
}
