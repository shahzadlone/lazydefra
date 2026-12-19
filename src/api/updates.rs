//! User-requested release metadata only. No workspace, CLI, credentials or asset downloads.
use super::{MAX_BODY, StatusCode, body, client_builder};
use anyhow::{Context, Result, ensure};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use semver::Version;
use serde::Deserialize;
use std::{net::ToSocketAddrs, sync::Arc, thread, time::Duration};
use tokio::sync::oneshot;

const LATEST: &str = "https://api.github.com/repos/sourcenetwork/lazydefra/releases/latest";

// Tokio waits for blocking getaddrinfo calls at shutdown, even after a request
// timeout. This one-shot lookup may outlive the check but must never hold up exit.
struct ReleaseResolver;

impl Resolve for ReleaseResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let (tx, rx) = oneshot::channel();
            thread::Builder::new().spawn(move || {
                let _ = tx.send((name.as_str(), 0).to_socket_addrs());
            })?;
            Ok(Box::new(rx.await??) as Addrs)
        })
    }
}

#[derive(Deserialize)]
struct Release<'a> {
    tag_name: &'a str,
    draft: bool,
    prerelease: bool,
}

fn summary(bytes: &[u8], installed: &str) -> Result<String> {
    // Only a validated stable version may reach the terminal, never notes or a remote URL.
    ensure!(
        bytes.trim_ascii_start().starts_with(b"{"),
        "Expected a release object"
    );
    let release: Release = serde_json::from_slice(bytes).context("Invalid release metadata")?;
    let tag = release
        .tag_name
        .strip_prefix('v')
        .context("Expected a vX.Y.Z release tag")?;
    let latest = Version::parse(tag).context("Invalid release version")?;
    ensure!(
        !release.draft && !release.prerelease && latest.pre.is_empty() && latest.build.is_empty(),
        "Expected a stable release"
    );
    let status = if latest.cmp_precedence(&Version::parse(installed)?).is_gt() {
        "Update available"
    } else {
        "No newer release"
    };
    Ok(format!("{status} · v{latest}"))
}

pub(crate) async fn check() -> Result<String> {
    let response = client_builder()
        .dns_resolver(Arc::new(ReleaseResolver))
        .timeout(Duration::from_secs(5))
        .user_agent("LazyDefra")
        .build()?
        .get(LATEST)
        .send()
        .await
        .context("Cannot reach GitHub for release information")?;
    ensure!(
        response.status() == StatusCode::OK,
        "Release check: HTTP {}",
        response.status()
    );
    let mut budget = MAX_BODY;
    summary(
        &body(response, &mut budget).await?,
        env!("CARGO_PKG_VERSION"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_numerically_without_suggesting_a_downgrade() -> Result<()> {
        let bytes =
            br#"{"tag_name":"v0.10.0","draft":false,"prerelease":false,"body":"irrelevant"}"#;
        for installed in ["0.9.9", "0.10.0-rc.1"] {
            assert_eq!(summary(bytes, installed)?, "Update available · v0.10.0");
        }
        for installed in ["0.10.0", "0.10.0+local", "1.0.0"] {
            assert_eq!(summary(bytes, installed)?, "No newer release · v0.10.0");
        }
        Ok(())
    }

    #[test]
    fn rejects_drafts_prereleases_and_untrusted_tags() {
        for data in [
            r#"{"tag_name":"v1.0.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"v1.0.0","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"v1.0.0-rc.1","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v1.0.0+local","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v2.0.0\u001b[31m","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v2.0.0"}"#,
            r#"["v2.0.0",false,false]"#,
        ] {
            assert!(summary(data.as_bytes(), "0.1.0").is_err());
        }
    }
}
