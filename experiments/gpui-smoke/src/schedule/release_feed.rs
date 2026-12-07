//! Read only the agreed rolling release. Authenticate metadata before fetching
//! executable bytes and authenticate those bytes before surfacing an offer.
use mpei_update_verify_proof::{MAX_MANIFEST, VerifyError, consent::RawOffer, verify_manifest};
use reqwest::{Client, StatusCode, Url, redirect};
use std::{io, path::Path, time::Duration};

const RELEASE: &str = "https://github.com/rteats/mpei-lite-win/releases/latest/download/";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asset {
    Manifest,
    Signature,
    Executable,
}

impl Asset {
    fn name(self) -> &'static str {
        match self {
            Self::Manifest => "update.json",
            Self::Signature => "update.json.sig",
            Self::Executable => "MPEI-Lite-Win.exe",
        }
    }

    fn allowed_url(self, url: &Url) -> bool {
        if url.scheme() != "https"
            || url.port_or_known_default() != Some(443)
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return false;
        }
        match url.host_str() {
            Some("github.com") => {
                let root = "/rteats/mpei-lite-win/releases/";
                url.query().is_none()
                    && url.path().strip_prefix(root).is_some_and(|path| {
                        path == format!("latest/download/{}", self.name())
                            || path == format!("download/latest/{}", self.name())
                    })
            }
            Some("release-assets.githubusercontent.com") => true,
            _ => false,
        }
    }

    async fn fetch(self, cap: usize) -> io::Result<Option<Vec<u8>>> {
        let client = Client::builder()
            .http1_only()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(25))
            .user_agent("MPEI-Lite-Win/0.1")
            .redirect(redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() <= 4 && self.allowed_url(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()
            .map_err(|_| io::Error::other("release client unavailable"))?;
        let mut response = client
            .get(format!("{RELEASE}{}", self.name()))
            .send()
            .await
            .map_err(|_| io::Error::other("release download unavailable"))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if response.status() != StatusCode::OK
            || response.content_length().is_some_and(|n| n > cap as u64)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid asset response",
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| io::Error::other("release download interrupted"))?
        {
            if chunk.len() > cap.saturating_sub(bytes.len()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "oversized release asset",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Some(bytes))
    }
}

fn rejected() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "release update verification failed",
    )
}

async fn collect(
    installed: &str,
    key: [u8; 32],
    mut fetch: impl AsyncFnMut(Asset, usize) -> io::Result<Option<Vec<u8>>>,
) -> io::Result<Option<RawOffer>> {
    let Some(manifest) = fetch(Asset::Manifest, MAX_MANIFEST).await? else {
        return Ok(None);
    };
    let signature = fetch(Asset::Signature, 64).await?.ok_or_else(rejected)?;
    let offer = match verify_manifest(installed, &key, &manifest, &signature) {
        Ok(offer) => offer,
        Err(VerifyError::NotNewer) => return Ok(None),
        Err(_) => return Err(rejected()),
    };
    let payload = fetch(Asset::Executable, offer.payload_size())
        .await?
        .ok_or_else(rejected)?;
    offer.verify_payload(&payload).map_err(|_| rejected())?;
    Ok(Some(RawOffer {
        manifest,
        signature,
        payload,
    }))
}

pub async fn check(installed: &str, key: [u8; 32]) -> io::Result<Option<RawOffer>> {
    collect(installed, key, async |asset, cap| asset.fetch(cap).await).await
}

pub fn replay(installed: &str, key: [u8; 32], root: &Path) -> io::Result<Option<RawOffer>> {
    if !cfg!(feature = "schedule-update-test") {
        return Err(rejected());
    }
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(collect(installed, key, async |asset, cap| {
            match super::release_install::read_regular(&root.join(asset.name()), cap) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        digest::{SHA256, digest},
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[tokio::test]
    async fn only_new_signed_metadata_requests_the_executable_at_its_signed_size() {
        let local = "2026.12.07.1";
        let payload = b"synthetic new Schedule image";
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
        let hash: String = digest(&SHA256, payload)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let bytes = format!(
            r#"{{"schema":1,"version":"2026.12.07.2","commit":"0123456789012345678901234567890123456789","asset":"MPEI-Lite-Win.exe","platform":"windows-x64","size":{},"sha256":"{hash}"}}"#,
            payload.len()
        );
        let signature = key.sign(bytes.as_bytes());
        let public: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        for (installed, signing_ok, expected_download) in [
            (local, true, true),
            ("2026.12.07.2", true, false),
            (local, false, false),
        ] {
            let mut requests = Vec::new();
            let result = collect(installed, public, async |asset, limit| {
                requests.push((asset, limit));
                Ok(Some(match asset {
                    Asset::Manifest => bytes.as_bytes().to_vec(),
                    Asset::Signature if signing_ok => signature.as_ref().to_vec(),
                    Asset::Signature => vec![0; 64],
                    Asset::Executable => payload.to_vec(),
                }))
            })
            .await;
            assert_eq!(
                requests.contains(&(Asset::Executable, payload.len())),
                expected_download
            );
            if expected_download {
                assert_eq!(result.unwrap().unwrap().payload, payload);
            } else if signing_ok {
                assert!(result.unwrap().is_none());
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn release_redirect_stays_on_https_and_does_not_change_repo_or_asset() {
        for (url, expected) in [
            (
                "https://github.com/rteats/mpei-lite-win/releases/download/latest/update.json",
                true,
            ),
            (
                "https://release-assets.githubusercontent.com/obj?sig=example",
                true,
            ),
            (
                "https://github.com/elsewhere/mpei-lite-win/releases/download/latest/update.json",
                false,
            ),
            (
                "https://github.com/rteats/mpei-lite-win/releases/download/latest/MPEI-Lite-Win.exe",
                false,
            ),
            ("http://release-assets.githubusercontent.com/obj", false),
            (
                "https://release-assets.githubusercontent.com.evil.example/obj",
                false,
            ),
            (
                "https://github.com:444/rteats/mpei-lite-win/releases/download/latest/update.json",
                false,
            ),
        ] {
            assert_eq!(
                Asset::Manifest.allowed_url(&reqwest::Url::parse(url).unwrap()),
                expected
            );
        }
    }
}
