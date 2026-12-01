use std::process::{Command, Stdio};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/noirphoria/void-hifi/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/noirphoria/void-hifi/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseUpdateInfo {
    pub tag_name: String,
    pub version_clean: String,
    pub html_url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate(String),
    UpdateAvailable(ReleaseUpdateInfo),
    Failed,
}

pub fn normalize_version_str(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    trimmed
        .split(['-', '+'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

pub fn parse_semver_tuple(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = normalize_version_str(raw);
    if clean.is_empty() {
        return None;
    }
    let mut parts = clean.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u32 = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_remote_newer(current: &str, remote: &str) -> bool {
    let Some(cur_t) = parse_semver_tuple(current) else {
        return false;
    };
    let Some(rem_t) = parse_semver_tuple(remote) else {
        return false;
    };
    rem_t > cur_t
}

pub fn parse_github_release_json(body: &str, current_version: &str) -> UpdateCheckOutcome {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return UpdateCheckOutcome::Failed;
    };

    if val.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
        || val
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    {
        return UpdateCheckOutcome::UpToDate(normalize_version_str(current_version));
    }

    let Some(tag_raw) = val.get("tag_name").and_then(|v| v.as_str()) else {
        return UpdateCheckOutcome::Failed;
    };
    let tag_name = tag_raw.trim().to_string();
    if tag_name.is_empty() {
        return UpdateCheckOutcome::Failed;
    }

    let version_clean = normalize_version_str(&tag_name);
    if parse_semver_tuple(&tag_name).is_none() {
        return UpdateCheckOutcome::Failed;
    }

    if is_remote_newer(current_version, &tag_name) {
        let html_url = val
            .get("html_url")
            .and_then(|v| v.as_str())
            .filter(|u| u.starts_with("https://"))
            .unwrap_or(GITHUB_RELEASES_PAGE)
            .to_string();
        let title = val
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&tag_name)
            .to_string();

        UpdateCheckOutcome::UpdateAvailable(ReleaseUpdateInfo {
            tag_name,
            version_clean,
            html_url,
            title,
        })
    } else {
        UpdateCheckOutcome::UpToDate(normalize_version_str(current_version))
    }
}

pub fn fetch_latest_github_release() -> UpdateCheckOutcome {
    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };

    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "-L",
        "--max-time",
        "8",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        &format!("User-Agent: VOID-HiFi-Player/{CURRENT_VERSION}"),
        "-w",
        "\n__VOID_UPD_STATUS:%{http_code}",
        GITHUB_LATEST_RELEASE_API,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let Ok(out) = cmd.output() else {
        return UpdateCheckOutcome::Failed;
    };
    let Ok(full) = String::from_utf8(out.stdout) else {
        return UpdateCheckOutcome::Failed;
    };
    let Some((body, code_str)) = full.rsplit_once("\n__VOID_UPD_STATUS:") else {
        return UpdateCheckOutcome::Failed;
    };
    let status: u16 = code_str.trim().parse().unwrap_or(0);
    if status != 200 {
        return UpdateCheckOutcome::Failed;
    }

    parse_github_release_json(body, CURRENT_VERSION)
}

pub fn open_external_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_accurately() {
        assert_eq!(parse_semver_tuple("v1.1.0"), Some((1, 1, 0)));
        assert_eq!(parse_semver_tuple("1.2"), Some((1, 2, 0)));
        assert!(is_remote_newer("1.1.0", "v1.1.1"));
        assert!(is_remote_newer("1.1.0", "v1.2.0"));
        assert!(is_remote_newer("1.1.0", "v2.0.0"));
        assert!(!is_remote_newer("1.1.0", "v1.1.0"));
        assert!(!is_remote_newer("1.2.0", "v1.1.9"));
    }

    #[test]
    fn parses_github_release_payloads() {
        let newer_json = r#"{
            "tag_name": "v1.2.0",
            "name": "VOID v1.2.0",
            "draft": false,
            "prerelease": false,
            "html_url": "https://github.com/noirphoria/void-hifi/releases/tag/v1.2.0"
        }"#;
        match parse_github_release_json(newer_json, "1.1.0") {
            UpdateCheckOutcome::UpdateAvailable(info) => {
                assert_eq!(info.tag_name, "v1.2.0");
                assert_eq!(info.version_clean, "1.2.0");
                assert_eq!(
                    info.html_url,
                    "https://github.com/noirphoria/void-hifi/releases/tag/v1.2.0"
                );
            }
            other => panic!("expected UpdateAvailable, got {other:?}"),
        }

        let same_json = r#"{
            "tag_name": "v1.1.0",
            "draft": false,
            "prerelease": false,
            "html_url": "https://github.com/noirphoria/void-hifi/releases/tag/v1.1.0"
        }"#;
        assert_eq!(
            parse_github_release_json(same_json, "1.1.0"),
            UpdateCheckOutcome::UpToDate("1.1.0".to_string())
        );
    }
}
