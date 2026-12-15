use serde::{Deserialize, Deserializer, Serialize, Serializer};
use strum::{Display, EnumIter, EnumProperty, EnumString, VariantArray};

/// The languages this fork translates between.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Display,
    EnumString,
    EnumIter,
    EnumProperty,
    VariantArray,
)]
#[strum(ascii_case_insensitive)]
pub enum Language {
    #[strum(
        to_string = "English",
        serialize = "en-US",
        serialize = "en",
        props(tag = "en-US")
    )]
    English,
    #[strum(
        to_string = "Japanese",
        serialize = "ja-JP",
        serialize = "ja",
        props(tag = "ja-JP")
    )]
    Japanese,
}

impl Language {
    pub const ALL: &'static [Self] = Self::VARIANTS;

    #[must_use]
    pub fn tag(self) -> &'static str {
        self.get_str("tag").expect("every language has a tag")
    }
}

impl Serialize for Language {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.tag())
    }
}

/// A tag this fork no longer offers (a language from an older configuration)
/// reads as English instead of making the whole configuration unreadable.
impl<'de> Deserialize<'de> for Language {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(String::deserialize(deserializer)?
            .parse()
            .unwrap_or(Self::English))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_tags_and_aliases() {
        assert_eq!("ja".parse(), Ok(Language::Japanese));
        assert_eq!("english".parse(), Ok(Language::English));
        assert!("not-a-language".parse::<Language>().is_err());
    }

    #[test]
    fn serde_uses_canonical_tags() {
        assert_eq!(
            serde_json::to_string(&Language::Japanese).unwrap(),
            "\"ja-JP\""
        );
        assert_eq!(
            serde_json::from_str::<Language>("\"ja\"").unwrap(),
            Language::Japanese
        );
    }

    #[test]
    fn a_language_no_longer_offered_reads_as_english() {
        assert_eq!(
            serde_json::from_str::<Language>("\"fr-FR\"").unwrap(),
            Language::English
        );
    }
}
