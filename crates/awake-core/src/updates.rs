use crate::json;
use std::collections::HashSet;
use std::process::{Command, Stdio};

pub struct AwakeRelease;

impl AwakeRelease {
    pub fn components(tag: &str) -> Option<[u32; 3]> {
        let text = tag.strip_prefix('v').unwrap_or(tag);
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        let a: u32 = parts[0].parse().ok()?;
        let b: u32 = parts[1].parse().ok()?;
        let c: u32 = parts[2].parse().ok()?;
        if format!("{a}.{b}.{c}") != text {
            return None;
        }
        Some([a, b, c])
    }

    pub fn package_url(version: &str) -> Option<String> {
        if version.starts_with('v') || Self::components(version).is_none() {
            return None;
        }
        Some(format!(
            "https://github.com/yashwanth941v/awake/releases/download/v{version}/Awake-{version}-arm64.pkg"
        ))
    }

    pub fn newer(data: &str, installed: &str) -> Result<Option<String>, ()> {
        let current = Self::components(installed).ok_or(())?;
        let parsed = json::parse(data)?;
        let releases = parsed.as_array().ok_or(())?;
        let mut best = current;
        for release in releases {
            let draft = release.get("draft").and_then(|v| v.as_bool()).unwrap_or(true);
            let prerelease = release
                .get("prerelease")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if draft || prerelease {
                continue;
            }
            let Some(tag) = release.get("tag_name").and_then(|v| v.as_str()) else {
                continue;
            };
            if !tag.starts_with('v') {
                continue;
            }
            let Some(version) = Self::components(tag) else {
                continue;
            };
            if version <= best {
                continue;
            }
            let ver_str = format!("{}.{}.{}", version[0], version[1], version[2]);
            let expected_pkg = format!("Awake-{ver_str}-arm64.pkg");
            let assets: HashSet<&str> = release
                .get("assets")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                        .collect()
                })
                .unwrap_or_default();
            if assets.contains(expected_pkg.as_str()) && assets.contains("appcast.xml") {
                best = version;
            }
        }
        if best == current {
            Ok(None)
        } else {
            Ok(Some(format!("{}.{}.{}", best[0], best[1], best[2])))
        }
    }

    /// Fetch latest release via system `/usr/bin/curl` (0 KB TLS crate overhead).
    pub fn fetch_sync(installed: &str) -> Result<Option<String>, ()> {
        let output = Command::new("/usr/bin/curl")
            .args([
                "-fsS",
                "--max-time",
                "15",
                "-H",
                "User-Agent: Awake",
                "https://api.github.com/repos/yashwanth941v/awake/releases?per_page=30",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| ())?;
        if !output.status.success() {
            return Err(());
        }
        let body = std::str::from_utf8(&output.stdout).map_err(|_| ())?;
        Self::newer(body, installed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_of_update_checks() {
        assert_eq!(AwakeRelease::newer("[]", "0.1.43"), Ok(None));
        assert_eq!(AwakeRelease::package_url("../1.0.0"), None);
        assert_eq!(
            AwakeRelease::package_url("1.0.0").as_deref(),
            Some("https://github.com/yashwanth941v/awake/releases/download/v1.0.0/Awake-1.0.0-arm64.pkg")
        );
        let sample = r#"[
            {"tag_name":"v0.1.42","draft":false,"prerelease":false,"assets":[{"name":"Awake-0.1.42-arm64.pkg"},{"name":"appcast.xml"}]},
            {"tag_name":"v0.1.100","draft":false,"prerelease":false,"assets":[{"name":"Awake-0.1.100-arm64.pkg"},{"name":"appcast.xml"}]},
            {"tag_name":"0.1.99","draft":false,"prerelease":false,"assets":[{"name":"Awake-0.1.99-arm64.pkg"},{"name":"appcast.xml"}]}
        ]"#;
        assert_eq!(
            AwakeRelease::newer(sample, "0.1.43"),
            Ok(Some("0.1.100".to_string()))
        );
        assert!(AwakeRelease::newer("bad", "1.0.0").is_err());
    }
}
