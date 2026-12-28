use anyhow::{Result, bail};
use salve_package::UpdateRequest;
use std::ffi::OsString;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Without a subcommand. Installs the attached package and, unless silent, opens the application.
    Install { silent: bool, desktop: bool },
    /// Started by the application to replace itself.
    Update(UpdateRequest),
    /// Started by Windows Settings.
    Uninstall { silent: bool },
}

impl Command {
    pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self> {
        let mut args = args.into_iter().peekable();
        if args.next_if(|arg| arg == UpdateRequest::COMMAND).is_some() {
            return UpdateRequest::parse(args)
                .map(Self::Update)
                .ok_or_else(|| anyhow::anyhow!("bad update request"));
        }
        let uninstall = args.next_if(|arg| arg == "uninstall").is_some();
        let (mut silent, mut desktop) = (false, true);
        for arg in args {
            match arg.to_str() {
                Some("--silent") => silent = true,
                Some("--no-desktop-shortcut") if !uninstall => desktop = false,
                _ => bail!("unknown argument: {}", arg.display()),
            }
        }
        Ok(if uninstall { Self::Uninstall { silent } } else { Self::Install { silent, desktop } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command> {
        Command::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn opening_the_file_installs() {
        assert_eq!(parse(&[]).unwrap(), Command::Install { silent: false, desktop: true });
        assert_eq!(
            parse(&["--silent", "--no-desktop-shortcut"]).unwrap(),
            Command::Install { silent: true, desktop: false }
        );
        assert_eq!(parse(&["uninstall", "--silent"]).unwrap(), Command::Uninstall { silent: true });
        assert!(matches!(parse(&["update", "p", "ab", "1", "--", "--background"]), Ok(Command::Update(_))));
        for args in [&["update"][..], &["--other"], &["uninstall", "--no-desktop-shortcut"], &["file.txt"]] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }
}
