//! Offline release tools. Run with cargo run -p xtask -- help.

mod args;
#[cfg(feature = "icons")]
mod icons;
mod keys;
mod releases;

use anyhow::{Result, bail};
use args::Args;

const HELP: &str = "
cargo run -p xtask -- <command> [arguments]

  keygen --dir <directory>
      Create update.key and update.pub. Set SALVE_UPDATE_KEY_PASSWORD to encrypt the key.
  check-key --key <update.key> --pubkey <key|file>
  sign --key <update.key> --feed <update.win.json> --app <id> [--pubkey <key|file>]
  verify --feed <update.win.json> --pubkey <key|file> --app <id>
      Also checks the package, which must be next to the feed.
  check-version --version <x.y.z> [--published <x.y.z>]
  pack --dir <application> --setup <salve-setup.exe> --app <id> --version <x.y.z> --exe <name.exe> --out <directory> [--notes <file>]
      Create the installer, the update package and its unsigned feed. The app shows the notes before restarting.
  icons
      Regenerate PNG and ICO files from the brand SVGs. Requires --features icons.
";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let args = Args::parse(args)?;
    match command.as_str() {
        "keygen" => keys::keygen(args),
        "check-key" => keys::check_key(args),
        "sign" => keys::sign(args),
        "verify" => keys::verify(args),
        "check-version" => releases::check_version(args),
        "pack" => releases::pack(args),
        #[cfg(feature = "icons")]
        "icons" => icons::generate(args),
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            Ok(())
        }
        other => bail!("unknown command: '{other}'\n{HELP}"),
    }
}
