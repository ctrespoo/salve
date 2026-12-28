use anyhow::{Context, Result, bail};
use std::collections::HashMap;

/// Each command consumes its own options and rejects the remaining arguments.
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
                    let value = args.next().with_context(|| format!("--{name} requires a value"))?;
                    if named.insert(name.to_owned(), value).is_some() {
                        bail!("duplicate option --{name}");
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
        self.optional(name).with_context(|| format!("missing --{name}"))
    }

    pub(crate) fn finish(self) -> Result<()> {
        if let Some(name) = self.named.keys().next() {
            bail!("unknown option --{name}");
        }
        if let Some(value) = self.free.first() {
            bail!("unexpected argument {value}");
        }
        Ok(())
    }
}
