//! Tells the user about a newer release. Nothing is downloaded or installed: the notice only links to the
//! download page.

use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Redirects to the page of the newest release, whose address ends in its tag. Unlike GitHub's API this has
/// no low limit per IP address, which people behind one address would share.
pub const DOWNLOAD_PAGE: &str = "https://github.com/nghiand1010/uniview/releases/latest";

type Version = [u32; 3];

/// "0.4.2" or "v0.4.2"; anything else (also pre-releases such as "v0.5.0-beta") is None.
fn parse(s: &str) -> Option<Version> {
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.').map(|p| p.parse().ok());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// The version that a release page's address stands for, if it is newer than `current`.
fn newer(release_url: &str, current: &str) -> Option<String> {
    let latest = parse(release_url.rsplit_once("/releases/tag/")?.1)?;
    (latest > parse(current)?).then(|| latest.map(|n| n.to_string()).join("."))
}

/// The version of this program.
pub fn current() -> String {
    // Testing: UNIVIEW_TEST_VERSION=0.1.0 pretends to be an old version. Not in released builds.
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("UNIVIEW_TEST_VERSION") {
        return v;
    }
    env!("CARGO_PKG_VERSION").into()
}

fn check() -> anyhow::Result<Option<String>> {
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(10)).build();
    let response = agent.head(DOWNLOAD_PAGE).call()?;
    let url = response.header("location").ok_or_else(|| anyhow::anyhow!("no redirect"))?;
    Ok(newer(url, &current()))
}

/// Looks for a newer version now and then once a day, in the background. The result is None until one is found.
pub fn watch(ctx: egui::Context) -> Arc<Mutex<Option<String>>> {
    let found = Arc::new(Mutex::new(None));
    let result = found.clone();
    let run = move || loop {
        // After a failure (perhaps the network is not up yet) try again sooner
        let wait = match check() {
            Ok(Some(version)) => {
                log::info!("version {version} is available");
                *result.lock().unwrap() = Some(version);
                ctx.request_repaint();
                24
            }
            Ok(None) => 24,
            Err(e) => {
                log::info!("looking for a new version: {e}");
                1
            }
        };
        std::thread::sleep(Duration::from_secs(wait * 3600));
    };
    if let Err(e) = std::thread::Builder::new().name("update".into()).spawn(run) {
        log::warn!("update check: {e}");
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_releases_count() {
        let new = |tag: &str, current: &str| newer(&format!("https://github.com/nghiand1010/uniview/releases/tag/{tag}"), current);
        assert_eq!(new("v0.4.3", "0.4.2").as_deref(), Some("0.4.3"));
        assert_eq!(new("v0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        for old in ["v0.4.2", "v0.4.1", "v0.3.9"] {
            assert_eq!(new(old, "0.4.2"), None, "{old}");
        }
        for odd in ["", "v1", "v1.0", "v1.0.0.0", "v1.0.0-beta", "v1.0.x", "latest"] {
            assert_eq!(new(odd, "0.4.2"), None, "{odd}");
        }
        // No release yet, or a sign-in page
        assert_eq!(newer("https://github.com/nghiand1010/uniview/releases", "0.4.2"), None);
        assert!(parse(env!("CARGO_PKG_VERSION")).is_some());
    }
}
