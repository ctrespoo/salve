//! Ferramentas de publicação do Salve: `cargo xtask <comando>` (ou `cargo run -p xtask -- <comando>`).

mod args;
mod compress;
mod keys;
mod releases;

use anyhow::{Result, bail};
use args::Args;

const HELP: &str = "\
uso: cargo run -p xtask -- <comando>

  keygen --dir <pasta>
      Cria update.key e update.pub. Com SALVE_UPDATE_KEY_PASSWORD, a chave privada é cifrada.
  sign --key <update.key> --feed <releases.win.json> --app <id> [--channel win] [--pubkey <chave|arquivo>]
      Gera <feed>.minisig e confere como o aplicativo conferiria. --pubkey é a embutida no build.
  verify --feed <releases.win.json> --pubkey <chave|arquivo> --app <id> [--channel win]
  compress <pasta>
      Cria .br e .gz ao lado dos arquivos web.
  check-version --version <x.y.z> [--feed <releases.win.json>]
      Exige SemVer simples e maior que a última versão do feed (feed ausente: primeira publicação).
  prune <pasta-releases> [--out <pasta-publicada>] [--keep-deltas 10] [--channel win]
      Mantém o último pacote completo e os últimos deltas. Com --out, copia só o que se publica
      (feed, assinatura, instalador, pacotes) e não mexe na origem; sem --out, apaga na origem.
";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let args = Args::parse(args)?;
    match command.as_str() {
        "keygen" => keys::keygen(args),
        "sign" => keys::sign(args),
        "verify" => keys::verify(args),
        "compress" => compress::run(args),
        "check-version" => releases::check_version(args),
        "prune" => releases::prune(args),
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            Ok(())
        }
        other => bail!("comando desconhecido: '{other}'\n{HELP}"),
    }
}
