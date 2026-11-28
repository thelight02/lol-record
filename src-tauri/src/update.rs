use reqwest::{redirect::Policy, Client};
use semver::Version;
use serde::Deserialize;
use std::time::Duration;

const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/thelight02/lol-record/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

impl Release {
    fn newer_version(&self, installed: &Version) -> Option<String> {
        if self.draft || self.prerelease {
            return None;
        }
        let tag = self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name);
        let latest = Version::parse(tag).ok()?;
        (latest.pre.is_empty() && latest.cmp_precedence(installed).is_gt())
            .then(|| latest.to_string())
    }
}

async fn latest_release() -> reqwest::Result<Release> {
    // A public, unauthenticated request, separate from the local game client.
    Client::builder()
        .user_agent(concat!(
            env!("CARGO_PKG_NAME"),
            "/",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout(Duration::from_secs(8))
        .redirect(Policy::none())
        .build()?
        .get(LATEST_RELEASE_API)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}

#[tauri::command]
pub async fn available_update(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let latest = latest_release().await.map_err(|e| e.to_string())?;
    Ok(latest.newer_version(&app.package_info().version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
        }
    }

    #[test]
    fn only_newer_stable_versions_notify() {
        let current = Version::parse("0.9.10").unwrap();
        assert_eq!(
            release("v0.10.0").newer_version(&current).as_deref(),
            Some("0.10.0")
        );
        assert_eq!(
            release("0.9.11").newer_version(&current).as_deref(),
            Some("0.9.11")
        );
        for tag in [
            "v0.9.10",
            "v0.9.9",
            "v0.9.10+build.2",
            "v1.0.0-rc.1",
            "nightly",
        ] {
            assert_eq!(release(tag).newer_version(&current), None, "{tag}");
        }
        assert_eq!(
            Release {
                draft: true,
                ..release("v1.0.0")
            }
            .newer_version(&current),
            None
        );
        assert_eq!(
            Release {
                prerelease: true,
                ..release("v1.0.0")
            }
            .newer_version(&current),
            None
        );
    }
}
