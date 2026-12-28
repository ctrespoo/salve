use std::{ffi::OsString, path::PathBuf};

/// Command line between the application and `Update.exe`.
///
/// The installed helper can be older than the package it applies. Keep reading the arguments below in every
/// future version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRequest {
    pub package: PathBuf,
    pub sha256: String,
    /// Process to wait for before replacing its files.
    pub process: u32,
    /// Arguments for the updated application.
    pub args: Vec<OsString>,
}

impl UpdateRequest {
    /// First argument that selects this command.
    pub const COMMAND: &str = "update";

    /// Complete argument list, starting with [`COMMAND`](Self::COMMAND).
    pub fn into_args(self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            Self::COMMAND.into(),
            self.package.into(),
            self.sha256.into(),
            self.process.to_string().into(),
            "--".into(),
        ];
        args.extend(self.args);
        args
    }

    /// Parse the arguments that follow [`COMMAND`](Self::COMMAND).
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Option<Self> {
        let package = args.next()?.into();
        let sha256 = args.next()?.into_string().ok()?;
        let process = args.next()?.to_str()?.parse().ok()?;
        (args.next()? == "--").then(|| Self { package, sha256, process, args: args.collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_round_trip() {
        let request = UpdateRequest {
            package: r"C:\a b\p.tar.zst".into(),
            sha256: "ab".into(),
            process: 42,
            args: vec!["--background".into(), "--".into(), "".into()],
        };
        let args = request.clone().into_args();
        assert_eq!(args[0], UpdateRequest::COMMAND);
        assert_eq!(UpdateRequest::parse(args.into_iter().skip(1)), Some(request));
        assert_eq!(UpdateRequest::parse(["x".into(), "y".into(), "z".into()].into_iter()), None);
    }
}
