use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct Icons;

macro_rules! icons {
    ($($name:ident),+ $(,)?) => {
        pub(crate) fn icon_bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!(stringify!($name), ".svg") => Some(include_bytes!(concat!(
                    "../../assets/icons/", stringify!($name), ".svg"))),)+
                _ => None,
            }
        }
    };
}

icons!(
    c, cpp, cs, css, doc, docx, file, folder, go, html, java, js, json, md, pdf, php, pptx, py,
    remote, sh, ts, vscode, vue, xml, yaml
);

// Some legacy icons declare an SVG DTD, which GPUI's SVG parser rejects.
fn svg_body(bytes: &[u8]) -> &[u8] {
    bytes.windows(4).position(|prefix| prefix == b"<svg").map_or(bytes, |start| &bytes[start..])
}

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = icon_bytes(path) {
            Ok(Some(Cow::Borrowed(svg_body(bytes))))
        } else {
            gpui_kit_assets::Assets.load(path)
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_kit_assets::Assets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_the_legacy_svg_prologue() {
        for name in ["folder.svg", "md.svg", "vscode.svg"] {
            let bytes = Icons.load(name).unwrap().unwrap();
            assert!(bytes.starts_with(b"<svg"), "{name}");
        }
    }
}
