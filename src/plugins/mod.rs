//! Plugins: sandboxed modules that contribute what a data provider can,
//! never what playback or the machine need.
//!
//! A plugin is one `.wasm` file (pure compute, no imports) plus a manifest.
//! The host [`host`] runs it inside wasmi with fuel and a memory cap, does
//! every fetch itself, and refuses anything the manifest does not allow.
//! [`manager`] knows which plugins are installed and the order each kind
//! asks them in. The app ships none: the built-in engines answer when no
//! plugin is installed, and the catalog at usewoofer.com is where plugins
//! come from.

pub mod catalog;
pub mod dev;
pub mod host;
pub mod manager;

use serde::{Deserialize, Serialize};

/// The plugin API this host speaks. A module wanting another version is
/// refused at the door, not mid-run.
pub const ABI_VERSION: i32 = 1;

/// The capability prefix every provider plugin must claim, followed by the
/// kind it answers: `lyrics`, `translate`, or `romanize`.
pub const PROVIDER_CAPABILITY: &str = "provider:";

pub fn provider_kind(capability: &str) -> Option<&str> {
    match capability.strip_prefix(PROVIDER_CAPABILITY)? {
        kind @ ("lyrics" | "translate" | "romanize") => Some(kind),
        _ => None,
    }
}

/// Who a plugin is, as its manifest says it. The host-side copy is the
/// source of truth: the allowlisted domains are the ones the user saw when
/// the plugin arrived, whatever a run of the module itself claims.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub api: i32,
    pub capabilities: Vec<String>,
    pub domains: Vec<String>,
    pub homepage: String,
    /// Options the user can set, handed to every run as `"settings"`.
    pub settings: Vec<PluginSetting>,
}

/// The most settings one plugin may ask the user about.
pub const MAX_SETTINGS: usize = 12;

pub type Options = std::collections::BTreeMap<String, String>;

/// One option a plugin offers: a key the run sees, a label the user sees,
/// and what kind of control draws it. Values always travel as strings —
/// `"true"`/`"false"` for a toggle, one of `options` for a choice.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginSetting {
    pub key: String,
    pub label: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: SettingKind,
    pub options: Vec<String>,
    pub default: String,
}

/// How a setting is drawn. A `secret` is masked on screen; it is still
/// stored in the settings file, so it suits API keys, not passwords.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    #[default]
    Text,
    Secret,
    Toggle,
    Choice,
}

impl PluginSetting {
    fn validate(&self) -> Result<(), String> {
        let key_ok = !self.key.is_empty()
            && self.key.len() <= 32
            && self.key.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            });
        if !key_ok {
            return Err(format!(
                "the setting key {:?} is not a short snake_case name",
                self.key
            ));
        }
        if self.label.trim().is_empty() || self.label.len() > 60 {
            return Err(format!("the setting {} needs a short label", self.key));
        }
        match self.kind {
            SettingKind::Choice if self.options.is_empty() => {
                Err(format!("the choice setting {} offers no options", self.key))
            }
            SettingKind::Choice
                if !self.default.is_empty() && !self.options.contains(&self.default) =>
            {
                Err(format!(
                    "the default of {} is not one of its options",
                    self.key
                ))
            }
            SettingKind::Toggle if !matches!(self.default.as_str(), "" | "true" | "false") => Err(
                format!("the toggle {} defaults to neither true nor false", self.key),
            ),
            _ => Ok(()),
        }
    }

    fn accepts(&self, value: &str) -> bool {
        match self.kind {
            SettingKind::Choice => self.options.iter().any(|option| option == value),
            SettingKind::Toggle => matches!(value, "true" | "false"),
            SettingKind::Text | SettingKind::Secret => true,
        }
    }

    /// The value a run sees when the user has set nothing.
    pub fn default_value(&self) -> String {
        match self.kind {
            SettingKind::Toggle if self.default.is_empty() => "false".to_string(),
            SettingKind::Choice if self.default.is_empty() => {
                self.options.first().cloned().unwrap_or_default()
            }
            _ => self.default.clone(),
        }
    }
}

impl PluginManifest {
    // fail fast on spelling mistakes in the authoring cli. the app can recover
    // from an invalid saved value by taking that setting's default instead.
    pub fn checked_options(&self, supplied: &Options) -> Result<Options, String> {
        for (key, value) in supplied {
            let Some(setting) = self.settings.iter().find(|setting| setting.key == *key) else {
                return Err(format!("unknown setting {key} for {}", self.id));
            };
            if !setting.accepts(value) {
                let allowed = match setting.kind {
                    SettingKind::Toggle => "true or false".to_owned(),
                    _ => setting.options.join(", "),
                };
                return Err(format!("invalid setting {key}, expected one of {allowed}"));
            }
        }
        Ok(self.options(Some(supplied)))
    }

    pub fn options(&self, saved: Option<&Options>) -> Options {
        self.settings
            .iter()
            .map(|setting| {
                let value = saved
                    .and_then(|values| values.get(&setting.key))
                    .filter(|value| setting.accepts(value))
                    .cloned()
                    .unwrap_or_else(|| setting.default_value());
                (setting.key.clone(), value)
            })
            .collect()
    }

    /// Reads a manifest, refusing what this host cannot load: unreadable
    /// JSON, no id, no capabilities, or an API it does not speak.
    pub fn parse(text: &str) -> Result<Self, String> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|error| format!("unreadable manifest: {error}"))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Whether the manifest says something this host is willing to load.
    pub fn validate(&self) -> Result<(), String> {
        Self::validate_id(&self.id)?;
        if self.api != ABI_VERSION {
            return Err(format!(
                "the manifest wants plugin API {}; this build speaks {ABI_VERSION}",
                self.api
            ));
        }
        if self.capabilities.is_empty() {
            return Err("the manifest claims no capabilities".to_string());
        }
        if self
            .capabilities
            .iter()
            .any(|capability| capability.trim().is_empty())
        {
            return Err("the manifest claims an empty capability".to_string());
        }
        if self.settings.len() > MAX_SETTINGS {
            return Err(format!(
                "the manifest asks for more than {MAX_SETTINGS} settings"
            ));
        }
        for (index, setting) in self.settings.iter().enumerate() {
            setting.validate()?;
            if self.settings[..index]
                .iter()
                .any(|earlier| earlier.key == setting.key)
            {
                return Err(format!("the manifest repeats the setting {}", setting.key));
            }
        }
        Ok(())
    }

    /// Whether `id` is safe to use as a plugin filename on every platform we
    /// support. A deliberately small ASCII slug avoids separators, device
    /// names, and Unicode normalization differences between filesystems.
    pub(crate) fn validate_id(id: &str) -> Result<(), String> {
        if id.is_empty() {
            return Err("the manifest names no id".to_string());
        }
        if id.len() > 64
            || !id.chars().all(|character| {
                character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || character == '-'
                    || character == '_'
            })
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        {
            return Err(format!(
                "the manifest id {:?} cannot be a portable plugin file name",
                id
            ));
        }
        let reserved = matches!(
            id.to_ascii_uppercase().as_str(),
            "CON" | "PRN" | "AUX" | "NUL"
        ) || (id.len() == 4
            && (id[..3].eq_ignore_ascii_case("COM") || id[..3].eq_ignore_ascii_case("LPT"))
            && id.as_bytes()[3].is_ascii_digit()
            && id.as_bytes()[3] != b'0');
        if reserved {
            return Err(format!(
                "the manifest id {:?} is reserved by the platform",
                id
            ));
        }
        Ok(())
    }

    /// The capability a provider plugin of `kind` must claim.
    pub fn provider_capability(kind: &str) -> String {
        format!("{PROVIDER_CAPABILITY}{kind}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wasm the plugin crates last built, when they did: the live
    /// test answers through those. Nothing in the app carries plugins,
    /// so the test skips quietly when the artifacts are not around.
    fn built_artifact(id: &str) -> Option<Vec<u8>> {
        std::fs::read(format!(
            "plugins/{id}/target/wasm32-unknown-unknown/release/woofer_plugin_{id}.wasm"
        ))
        .ok()
    }

    #[test]
    #[ignore = "speaks to the live endpoint, and needs the plugin crates built"]
    fn the_built_plugins_answer_over_the_network() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let input = ["こんにちは、世界"];
        for id in ["translate", "romanize"] {
            let Some(wasm) = built_artifact(id) else {
                eprintln!("the {id} crate has no built wasm; skipping");
                continue;
            };
            let manifest = host::validate(&wasm).expect("the plugin loads");
            let kind = match manifest.capabilities.first().map(String::as_str) {
                Some(capability) => capability
                    .strip_prefix(PROVIDER_CAPABILITY)
                    .expect("a provider capability")
                    .to_string(),
                None => panic!("the {id} plugin claims no capability"),
            };
            let found = runtime.block_on(host::run_translation_with_options(
                &wasm,
                &manifest,
                &kind,
                "en",
                &input,
                manifest.options(None),
            ));
            let translation = found.expect("the plugin answers").expect("not a miss");
            let own = match kind.as_str() {
                "translate" => &translation.translated,
                _ => &translation.romanized,
            };
            assert!(
                own.iter()
                    .any(|line| line.as_deref().is_some_and(|line| !line.is_empty())),
                "{kind} produced nothing: {translation:?}"
            );
        }
    }

    #[test]
    fn a_manifest_is_refused_when_it_asks_for_another_api() {
        let text = r#"{"id":"x","api":2,"capabilities":["provider:translate"]}"#;
        let error = PluginManifest::parse(text).unwrap_err();
        assert!(error.contains("plugin API 2"));
    }

    #[test]
    fn settings_are_read_and_checked() {
        let base = |settings: &str| {
            format!(
                r#"{{"id":"x","api":1,"capabilities":["provider:translate"],"settings":{settings}}}"#
            )
        };
        let manifest = PluginManifest::parse(&base(
            r#"[{"key":"api_key","label":"API key","type":"secret"},
                {"key":"style","label":"Style","type":"choice","options":["formal","casual"]},
                {"key":"fast","label":"Fast","type":"toggle"}]"#,
        ))
        .unwrap();
        assert_eq!(manifest.settings[0].kind, SettingKind::Secret);
        assert_eq!(manifest.settings[1].default_value(), "formal");
        assert_eq!(manifest.settings[2].default_value(), "false");

        let values = Options::from([("style".into(), "casual".into())]);
        let resolved = manifest.checked_options(&values).unwrap();
        assert_eq!(resolved["style"], "casual");
        assert_eq!(resolved["fast"], "false");
        for key in ["style", "fast", "typo"] {
            let invalid = Options::from([(key.into(), "private-value".into())]);
            let error = manifest.checked_options(&invalid).unwrap_err();
            assert!(error.contains(key) && !error.contains("private-value"));
            assert_eq!(manifest.options(Some(&invalid)), manifest.options(None));
        }

        for bad in [
            r#"[{"key":"Bad Key","label":"x"}]"#,
            r#"[{"key":"k","label":""}]"#,
            r#"[{"key":"k","label":"x","type":"choice"}]"#,
            r#"[{"key":"k","label":"x","type":"choice","options":["a"],"default":"b"}]"#,
            r#"[{"key":"k","label":"x","type":"toggle","default":"yes"}]"#,
            r#"[{"key":"k","label":"x"},{"key":"k","label":"y"}]"#,
        ] {
            assert!(PluginManifest::parse(&base(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_manifest_is_refused_when_it_names_nothing() {
        assert!(PluginManifest::parse(r#"{"api":1,"capabilities":["x"]}"#).is_err());
        assert!(PluginManifest::parse(r#"{"id":"x","api":1}"#).is_err());
        assert!(PluginManifest::parse("not json").is_err());
    }

    #[test]
    fn a_manifest_cannot_escape_the_plugin_directory() {
        for id in [
            "../outside",
            "foo/bar",
            "foo\\bar",
            "foo:bar",
            "C:",
            "\u{0}",
            "name.with.dot",
            "-leading",
            "trailing-",
        ] {
            let text = format!(r#"{{"id":{id:?},"api":1,"capabilities":["provider:translate"]}}"#);
            assert!(PluginManifest::parse(&text).is_err(), "{id:?}");
        }
    }

    #[test]
    fn a_manifest_refuses_windows_device_names() {
        for id in [
            "CON", "con", "PRN", "AUX", "NUL", "COM1", "com9", "LPT1", "lpt9",
        ] {
            let text = format!(r#"{{"id":{id:?},"api":1,"capabilities":["provider:translate"]}}"#);
            assert!(PluginManifest::parse(&text).is_err(), "{id:?}");
        }
        // The zero variants are ordinary portable slugs, not DOS devices.
        for id in ["com0", "lpt0", "plugin-1", "plugin_1"] {
            let text = format!(r#"{{"id":{id:?},"api":1,"capabilities":["provider:translate"]}}"#);
            assert!(PluginManifest::parse(&text).is_ok(), "{id:?}");
        }
        let uppercase = r#"{"id":"Plugin","api":1,"capabilities":["provider:translate"]}"#;
        assert!(PluginManifest::parse(uppercase).is_err());
    }

    #[test]
    fn a_capability_is_named_for_its_kind() {
        assert_eq!(
            PluginManifest::provider_capability("romanize"),
            "provider:romanize"
        );
        assert_eq!(
            PluginManifest::provider_capability("lyrics"),
            "provider:lyrics"
        );
    }
}
