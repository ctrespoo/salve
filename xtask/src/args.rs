use anyhow::{Context, Result, bail};
use std::collections::HashMap;

/// Each command consumes its own options and rejects the remaining arguments.
pub(crate) struct Args {
    named: HashMap<String, String>,
}

impl Args {
    pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut named = HashMap::new();
        while let Some(arg) = args.next() {
            let Some(name) = arg.strip_prefix("--") else { bail!("unexpected argument {arg}") };
            let value = args.next().with_context(|| format!("--{name} requires a value"))?;
            if named.insert(name.to_owned(), value).is_some() {
                bail!("duplicate option --{name}");
            }
        }
        Ok(Self { named })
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
        Ok(())
    }
}
