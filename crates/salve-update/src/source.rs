use crate::feed::{self, MAX_FEED_BYTES, MAX_PACKAGE_BYTES};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};
use url::Url;
use velopack::{Error, VelopackAsset, VelopackAssetFeed, bundle::Manifest, sources::UpdateSource};

/// Velopack source that accepts only a feed signed with the key embedded in the app.
#[derive(Clone)]
pub(crate) struct SignedHttpSource {
    base: Url,
    public_key: &'static str,
    /// Velopack does not report progress on delta downloads. Startup also checks received bytes.
    received: Arc<AtomicU64>,
}

impl SignedHttpSource {
    pub(crate) fn new(base: Url, public_key: &'static str, received: Arc<AtomicU64>) -> Self {
        Self { base, public_key, received }
    }

    fn get(&self, name: &str, body: Duration) -> Result<ureq::http::Response<ureq::Body>, Error> {
        let url = self.base.join(name).map_err(|error| refused(error.to_string()))?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(self.base.scheme() == "https")
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(Duration::from_secs(10)))
            .timeout_recv_body(Some(body))
            .build()
            .into();
        agent.get(url.as_str()).header("Cache-Control", "no-cache").call().map_err(|error| {
            let kind = match error {
                ureq::Error::StatusCode(404) => io::ErrorKind::NotFound,
                _ => io::ErrorKind::NotConnected,
            };
            Error::Io(io::Error::new(kind, format!("{name}: {error}")))
        })
    }

    fn get_small(&self, name: &str) -> Result<Vec<u8>, Error> {
        self.get(name, Duration::from_secs(10))?
            .body_mut()
            .with_config()
            .limit(MAX_FEED_BYTES)
            .read_to_vec()
            .map_err(|error| Error::Io(io::Error::new(io::ErrorKind::NotConnected, error.to_string())))
    }
}

fn refused(detail: String) -> Error {
    Error::Io(io::Error::new(io::ErrorKind::InvalidData, detail))
}

impl UpdateSource for SignedHttpSource {
    fn get_release_feed(
        &self,
        channel: &str,
        app: &Manifest,
        _staged_user_id: &str,
    ) -> Result<VelopackAssetFeed, Error> {
        let name = format!("releases.{channel}.json");
        let bytes = self.get_small(&name)?;
        let signature = self.get_small(&format!("{name}.minisig"))?;
        let signature = String::from_utf8(signature).map_err(|error| refused(error.to_string()))?;
        let text = feed::verify_feed(&bytes, &signature, self.public_key, &app.id, channel)
            .map_err(|error| refused(error.to_string()))?;
        Ok(serde_json::from_str(text)?)
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress: Option<Sender<i16>>,
    ) -> Result<(), Error> {
        if !feed::is_package_file_name(&asset.FileName) || asset.Size > MAX_PACKAGE_BYTES {
            return Err(refused(format!("rejected package: '{}'", asset.FileName)));
        }
        let response = self.get(&asset.FileName, Duration::from_secs(60 * 60))?;
        // Reading one extra byte is enough for Velopack to reject an oversized package.
        let mut body = response.into_body().into_reader().take(asset.Size + 1);
        let mut out = File::create(local_file)?;
        let mut buffer = vec![0u8; 64 * 1024];
        let (mut done, mut last) = (0u64, -1i16);
        loop {
            let read = body
                .read(&mut buffer)
                .map_err(|error| Error::Io(io::Error::new(io::ErrorKind::NotConnected, error)))?;
            if read == 0 {
                return Ok(());
            }
            out.write_all(&buffer[..read])?;
            done += read as u64;
            self.received.fetch_add(read as u64, Ordering::Relaxed);
            let percent = (done * 100 / asset.Size.max(1)).min(100) as i16;
            if percent != last {
                last = percent;
                // Continue downloading even if no one is listening for progress.
                if let Some(progress) = &progress {
                    let _ = progress.send(percent);
                }
            }
        }
    }
}
