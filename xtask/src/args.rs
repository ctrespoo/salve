use anyhow::{Context, Result, bail};
use std::collections::HashMap;

/// `--nome valor` e argumentos soltos. Cada comando retira o que conhece; o resto é erro.
pub(crate) struct Args {
    named: HashMap<String, String>,
    free: Vec<String>,
}

impl Args {
    pub(crate) fn parse(args: impl Iterator<Item = String>) -> Result<Self> {
        let mut args = args;
        let (mut named, mut free) = (HashMap::new(), Vec::new());
        while let Some(arg) = args.next() {
            match arg.strip_prefix("--") {
                Some(name) => {
                    let value = args.next().with_context(|| format!("--{name} precisa de um valor"))?;
                    if named.insert(name.to_owned(), value).is_some() {
                        bail!("--{name} repetido");
                    }
                }
                None => free.push(arg),
            }
        }
        Ok(Self { named, free })
    }

    pub(crate) fn optional(&mut self, name: &str) -> Option<String> {
        self.named.remove(name)
    }

    pub(crate) fn required(&mut self, name: &str) -> Result<String> {
        self.optional(name).with_context(|| format!("falta --{name}"))
    }

    pub(crate) fn positional(&mut self, what: &str) -> Result<String> {
        if self.free.is_empty() {
            bail!("falta {what}");
        }
        Ok(self.free.remove(0))
    }

    /// Depois de retirar tudo: um argumento sobrando é erro de digitação.
    pub(crate) fn finish(self) -> Result<()> {
        if let Some(name) = self.named.keys().next() {
            bail!("opção desconhecida: --{name}");
        }
        if let Some(value) = self.free.first() {
            bail!("argumento a mais: {value}");
        }
        Ok(())
    }
}
