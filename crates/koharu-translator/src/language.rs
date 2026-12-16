use serde::{Serialize, Serializer};
use strum::{Display, EnumProperty, EnumString};

/// Japanese is always the source and English always the target; the enum
/// names both so a translation request can say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, EnumString, EnumProperty)]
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
    fn tags_are_canonical_and_serialized() {
        assert_eq!(Language::English.tag(), "en-US");
        assert_eq!(
            serde_json::to_string(&Language::Japanese).unwrap(),
            "\"ja-JP\""
        );
    }
}
