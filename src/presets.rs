//! Factory and user presets.
//!
//! A preset is a name, a category and a map of parameter id to plain value (percentages as
//! 0..1, times in ms or s, frequencies in Hz, gain in dB, switches as 0/1, the shimmer interval
//! as its index). Anything a preset leaves out loads at its default, so files stay short and
//! keep working when parameters are added later.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;

use nih_plug::prelude::*;
use serde::{Deserialize, Serialize};

const FACTORY_JSON: &str = include_str!("../presets/factory.json");
pub const USER_CATEGORY: &str = "Yours";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Preset {
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
}

/// The built-in presets, in browsing order.
pub fn factory() -> &'static [Preset] {
    static FACTORY: OnceLock<Vec<Preset>> = OnceLock::new();
    FACTORY.get_or_init(|| serde_json::from_str(FACTORY_JSON).unwrap_or_default())
}

/// Where user presets live: `Documents/Lothlorien/Presets`.
pub fn user_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join("Documents").join("Lothlorien").join("Presets"))
}

/// Every readable preset file in the user folder, sorted by name.
pub fn load_user() -> Vec<Preset> {
    let Some(dir) = user_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut presets: Vec<Preset> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("json")))
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .filter_map(|text| serde_json::from_str::<Preset>(&text).ok())
        .map(|mut p| {
            p.category = USER_CATEGORY.to_string();
            p
        })
        .collect();
    presets.sort_by_key(|p| p.name.to_lowercase());
    presets
}

/// A file name that is safe on every platform.
fn file_stem(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() {
        String::from("Untitled")
    } else {
        cleaned
    }
}

/// Write a preset to the user folder, replacing any preset with the same name.
pub fn save_user(preset: &Preset) -> io::Result<PathBuf> {
    let dir = user_dir().ok_or_else(|| io::Error::other("no home folder found"))?;
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", file_stem(&preset.name)));
    let text = serde_json::to_string_pretty(preset).map_err(io::Error::other)?;
    fs::write(&path, text)?;
    Ok(path)
}

/// Snapshot every parameter as a preset.
pub fn capture(params: &impl Params, name: &str) -> Preset {
    let values = params
        .param_map()
        .into_iter()
        // SAFETY: the pointers come from `params`, which outlives this call.
        .map(|(id, ptr, _)| (id, unsafe { ptr.unmodulated_plain_value() }))
        .collect();
    Preset {
        name: name.trim().to_string(),
        category: USER_CATEGORY.to_string(),
        params: values,
    }
}

/// Load a preset through the host, so the changes are seen, recorded and undoable like any
/// other parameter edit. Parameters the preset does not mention go back to their defaults.
pub fn apply(params: &impl Params, setter: &ParamSetter, preset: &Preset) {
    for (id, ptr, _) in params.param_map() {
        // SAFETY: the pointers come from `params`, which outlives this call.
        unsafe {
            let normalized = match preset.params.get(&id) {
                Some(&plain) => ptr.preview_normalized(plain),
                None => ptr.default_normalized_value(),
            };
            if (ptr.unmodulated_normalized_value() - normalized).abs() > 1e-6 {
                setter.raw_context.raw_begin_set_parameter(ptr);
                setter.raw_context.raw_set_parameter_normalized(ptr, normalized);
                setter.raw_context.raw_end_set_parameter(ptr);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LothlorienParams;
    use std::collections::HashSet;

    #[test]
    fn factory_presets_are_valid() {
        let presets: Vec<Preset> =
            serde_json::from_str(FACTORY_JSON).expect("factory.json must parse");
        assert!(presets.len() >= 60, "only {} factory presets", presets.len());

        let params = LothlorienParams::default();
        let map: BTreeMap<String, ParamPtr> =
            params.param_map().into_iter().map(|(id, ptr, _)| (id, ptr)).collect();

        let mut names = HashSet::new();
        for p in &presets {
            assert!(!p.name.trim().is_empty());
            assert!(!p.category.trim().is_empty(), "{} has no category", p.name);
            assert!(names.insert(p.name.clone()), "duplicate preset name {}", p.name);
            for (id, &value) in &p.params {
                let ptr = map
                    .get(id)
                    .unwrap_or_else(|| panic!("{}: unknown parameter '{id}'", p.name));
                let back = unsafe { ptr.preview_plain(ptr.preview_normalized(value)) };
                let tolerance = 1e-3 * value.abs().max(1.0);
                assert!(
                    (back - value).abs() <= tolerance,
                    "{}: {id} = {value} is out of range (clamps to {back})",
                    p.name
                );
            }
        }
        println!("{} factory presets in {} categories", presets.len(), {
            presets.iter().map(|p| &p.category).collect::<HashSet<_>>().len()
        });
    }

    #[test]
    fn file_names_are_sanitised() {
        assert_eq!(file_stem("  Hall: big/wide?  "), "Hall_ big_wide_");
        assert_eq!(file_stem("..."), "___");
        assert_eq!(file_stem(""), "Untitled");
    }
}
