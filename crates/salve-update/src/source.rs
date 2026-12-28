use crate::feed::{self, FEED_NAME, MAX_FEED_BYTES, Release};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};
use thiserror::Error;
use url::Url;

#[derive(Debug, Error)]
pub(crate) enum UpdateError {
    #[error("{0}")]
    Offline(String),
    #[error("{0} is not published")]
    NotFound(String),
    #[error("{0}")]
    Rejected(String),
    #[error(transparent)]
    Storage(#[from] io::Error),
}

/// Published releases, accepted only with the key embedded in the app.
pub(crate) struct Source {
    base: Url,
    public_key: &'static str,
    app_id: String,
}

impl Source {
    pub(crate) fn new(base: Url, public_key: &'static str, app_id: String) -> Self {
        Self { base, public_key, app_id }
    }

    fn get(&self, name: &str, body: Duration) -> Result<ureq::http::Response<ureq::Body>, UpdateError> {
        let url = self.base.join(name).map_err(|error| UpdateError::Rejected(error.to_string()))?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(self.base.scheme() == "https")
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(Duration::from_secs(10)))
            .timeout_recv_body(Some(body))
            .build()
            .into();
        agent.get(url.as_str()).header("Cache-Control", "no-cache").call().map_err(|error| match error {
            ureq::Error::StatusCode(404) => UpdateError::NotFound(name.to_owned()),
            error => UpdateError::Offline(format!("{name}: {error}")),
        })
    }

    fn get_small(&self, name: &str) -> Result<Vec<u8>, UpdateError> {
        self.get(name, Duration::from_secs(10))?
            .body_mut()
            .with_config()
            .limit(MAX_FEED_BYTES)
            .read_to_vec()
            .map_err(|error| UpdateError::Offline(format!("{name}: {error}")))
    }

    /// Latest published release.
    pub(crate) fn latest(&self) -> Result<Release, UpdateError> {
        let refused = |error: String| UpdateError::Rejected(error);
        let bytes = self.get_small(FEED_NAME)?;
        let signature = self.get_small(&format!("{FEED_NAME}.minisig"))?;
        let signature = String::from_utf8(signature).map_err(|error| refused(error.to_string()))?;
        feed::verify_feed(&bytes, &signature, self.public_key, &self.app_id)
            .map_err(|error| refused(error.to_string()))
    }

    /// Write a package to `file`, reporting the bytes received so far. The caller verifies the contents.
    pub(crate) fn download(
        &self,
        release: &Release,
        file: &Path,
        mut received: impl FnMut(u64),
    ) -> Result<(), UpdateError> {
        let response = self.get(&release.file, Duration::from_secs(60 * 60))?;
        // One extra byte is enough to detect an oversized package.
        let mut body = response.into_body().into_reader().take(release.size + 1);
        let mut out = File::create(file)?;
        let mut buffer = vec![0u8; 64 * 1024];
        let mut done = 0;
        loop {
            let read = body.read(&mut buffer).map_err(|error| UpdateError::Offline(error.to_string()))?;
            if read == 0 {
                return Ok(());
            }
            out.write_all(&buffer[..read])?;
            done += read as u64;
            received(done);
        }
    }
}
