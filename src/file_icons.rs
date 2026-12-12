use crate::git::File;
use crate::zoom::dp;
use gpui::{Img, Styled, img};
use rust_embed::RustEmbed;
use serde::Deserialize;
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

#[derive(RustEmbed)]
#[folder = "assets/bearded/icons/"]
struct Artwork;

pub fn asset(file: &str) -> Option<Cow<'static, [u8]>> {
    Artwork::get(file).map(|file| file.data)
}

type Associations = HashMap<String, String>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Variant {
    file: String,
    file_names: Associations,
    file_extensions: Associations,
    language_ids: Associations,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    icon_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pack {
    icon_definitions: HashMap<String, Definition>,
    #[serde(flatten)]
    dark: Variant,
    light: Variant,
}

#[derive(Deserialize)]
struct Languages {
    names: Associations,
    extensions: Associations,
}

static PACK: LazyLock<Pack> = LazyLock::new(|| {
    let mut pack: Pack =
        serde_json::from_str(include_str!("../assets/bearded/icons.json")).unwrap();
    let definitions = &pack.icon_definitions;
    for (variant, light) in [(&mut pack.dark, false), (&mut pack.light, true)] {
        // The light manifest calls its generic icon "_file_light", while the
        // bundled definition is "file_light".
        if !definitions.contains_key(&variant.file) {
            variant.file = variant.file.trim_start_matches('_').to_owned();
        }
        for map in [
            &mut variant.file_names,
            &mut variant.file_extensions,
            &mut variant.language_ids,
        ] {
            // Some upstream associations name artwork absent from this release.
            map.retain(|_, id| definitions.contains_key(id));
            if light {
                for id in map.values_mut() {
                    if let Some((light_id, _)) = definitions.get_key_value(&format!("light_{id}")) {
                        id.clone_from(light_id);
                    }
                }
            }
        }
        // Keep case-specific names such as Cargo.lock as well as their aliases.
        let mut aliases = variant
            .file_names
            .iter()
            .filter(|(name, _)| name.to_ascii_lowercase() != **name)
            .map(|(name, id)| (name.clone(), id.clone()))
            .collect::<Vec<_>>();
        aliases.sort_unstable();
        for (name, id) in aliases {
            variant
                .file_names
                .entry(name.to_ascii_lowercase())
                .or_insert(id);
        }
    }
    pack
});
static LANGUAGES: LazyLock<Languages> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/bearded/languages.json")).unwrap()
});

pub fn filename_icon(name: &str, dark: bool) -> &'static str {
    let v = if dark { &PACK.dark } else { &PACK.light };
    let lower = name.to_ascii_lowercase();
    let suffixes = || lower.match_indices('.').map(|(at, _)| &lower[at + 1..]);
    let id = v
        .file_names
        .get(name)
        .or_else(|| v.file_names.get(&lower))
        .or_else(|| suffixes().find_map(|ext| v.file_extensions.get(ext)))
        .or_else(|| {
            let lang = LANGUAGES
                .names
                .get(&lower)
                .or_else(|| suffixes().find_map(|ext| LANGUAGES.extensions.get(ext)));
            lang.and_then(|id| v.language_ids.get(id))
        })
        .unwrap_or(&v.file);
    PACK.icon_definitions[id]
        .icon_path
        .trim_start_matches("./icons/")
}

pub fn artwork(file: &File, dark: bool) -> &'static str {
    let path = if file.status == 'D' {
        &file.before
    } else {
        &file.path
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    filename_icon(name, dark)
}

pub fn icon(file: &File, dark: bool, size: f32) -> Img {
    image(artwork(file, dark), size)
}

pub fn image_source(artwork: &'static str) -> gpui::ImageSource {
    format!("bearded/{artwork}").into()
}

pub fn image(artwork: &'static str, size: f32) -> Img {
    img(image_source(artwork)).size(dp(size)).flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_bundled_artwork_in_both_appearances() {
        for dark in [true, false] {
            for (name, icon) in [
                ("package.json", "npm.svg"),
                ("types.d.ts", "typescriptdef.svg"),
                ("App.TSX", "reactts.svg"),
                ("index.ts", "typescript.svg"),
                ("Cargo.lock", "cargolock.svg"),
                (
                    "unknown.extension",
                    if dark { "file.svg" } else { "file_light.svg" },
                ),
                (
                    ".editorconfig",
                    if dark {
                        "editorconfig.svg"
                    } else {
                        "light_editorconfig.svg"
                    },
                ),
            ] {
                let resolved = filename_icon(name, dark);
                assert_eq!(resolved, icon, "{name}");
                assert!(asset(resolved).is_some());
            }
        }
        for definition in PACK.icon_definitions.values() {
            assert!(asset(definition.icon_path.trim_start_matches("./icons/")).is_some());
        }
    }
}
