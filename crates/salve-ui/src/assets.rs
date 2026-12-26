use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// Recursos locais da interface. Use em `application().with_assets(Assets)`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        // Os componentes do gpui-kit pedem os ícones deles em `icons/`. São os mesmos do Lucide.
        let kit = path.strip_prefix("icons/").map(|name| match name {
            "close.svg" => "icones/x.svg".to_owned(),
            "loader.svg" => "icones/loader-circle.svg".to_owned(),
            name => format!("icones/{name}"),
        });
        let path = kit.as_deref().unwrap_or(path);
        let found = FILES.binary_search_by_key(&path, |(name, _)| *name).ok();
        Ok(found.map(|index| Cow::Borrowed(FILES[index].1)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let names = FILES.iter().map(|(name, _)| *name).filter(|name| name.starts_with(path));
        Ok(names.map(SharedString::from).collect())
    }
}

#[test]
fn kit_icons_are_embedded() {
    for name in ["eye", "eye-off", "check", "close", "search", "loader", "loader-circle", "chevron-down"] {
        assert!(Assets.load(&format!("icons/{name}.svg")).unwrap().is_some(), "{name}");
    }
}

#[test]
fn packaged_resources_exclude_demo_data() {
    assert!(FILES.windows(2).all(|v| v[0].0 < v[1].0));
    for name in ["marca/simbolo.png", "arte/lajes.png", "icones/mic.svg", "fontes/Manrope.ttf"] {
        assert!(Assets.load(name).unwrap().is_some_and(|b| !b.is_empty()), "{name}");
    }
    assert_eq!(FILES.iter().filter(|v| v.0.ends_with(".wav")).count(), 12);
    assert!(!FILES.iter().any(|v| matches!(v.0, "arte/curva.png" | "arte/retratos.png")));
}
