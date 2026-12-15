//! Unicode line breaking with language-aware segmentation and optional hyphenation.

use std::ops::Range;

use hypher::{Lang, hyphenate_bounded};
use icu_properties::{
    CodePointMapData,
    props::LineBreak,
};
use icu_segmenter::{
    LineSegmenter, LineSegmenterBorrowed,
    options::LineBreakOptions,
};

/// A line break candidate with its byte offset and whether it is mandatory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineBreakOpportunity {
    pub offset: usize,
    pub is_mandatory: bool,
}

/// Synthetic suffix to render only when a line actually breaks here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineBreakSuffix {
    Hyphen,
}

impl LineBreakSuffix {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hyphen => "-",
        }
    }
}

/// A trimmed line segment ready for shaping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSegment {
    /// Range of visible text for this segment, excluding trailing mandatory break chars.
    pub range: Range<usize>,
    /// Byte offset where the next segment begins in the original string.
    pub next_offset: usize,
    /// Whether this segment ends with a mandatory break in the original text.
    pub is_mandatory: bool,
    /// Suffix to draw if this segment is the final segment on a wrapped line.
    pub break_suffix: Option<LineBreakSuffix>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HyphenationOptions {
    /// Pattern dictionary used to find valid break points.
    pub language: Lang,
    /// Words shorter than this remain intact.
    pub minimum_word_length: usize,
    /// Minimum characters retained before a discretionary break.
    pub minimum_prefix_length: usize,
    /// Minimum characters retained after a discretionary break.
    pub minimum_suffix_length: usize,
}

impl HyphenationOptions {
    #[must_use]
    pub fn new(language: Lang, minimum_word_length: usize) -> Self {
        let (minimum_prefix_length, minimum_suffix_length) = language.bounds();
        Self {
            language,
            minimum_word_length,
            minimum_prefix_length,
            minimum_suffix_length,
        }
    }

    #[must_use]
    pub fn with_fragment_bounds(
        mut self,
        minimum_prefix_length: usize,
        minimum_suffix_length: usize,
    ) -> Self {
        self.minimum_prefix_length = minimum_prefix_length;
        self.minimum_suffix_length = minimum_suffix_length;
        self
    }
}

/// Line breaker using ICU4X.
pub struct LineBreaker {
    segmenter: LineSegmenterBorrowed<'static>,
    hyphenation: Option<HyphenationOptions>,
}

fn trim_mandatory_break_suffix(text: &str, start: usize, end: usize) -> usize {
    let mut trimmed_end = end;
    while trimmed_end > start {
        let Some(ch) = text[..trimmed_end].chars().next_back() else {
            break;
        };
        if !matches!(ch, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}') {
            break;
        }
        trimmed_end -= ch.len_utf8();
    }
    trimmed_end
}

impl LineBreaker {
    /// Creates a language-aware line breaker.
    #[must_use]
    pub fn new() -> Self {
        Self {
            segmenter: LineSegmenter::new_auto(LineBreakOptions::default()),
            hyphenation: None,
        }
    }

    /// Enable pattern-based discretionary word hyphenation.
    #[must_use]
    pub fn with_hyphenation(mut self, options: HyphenationOptions) -> Self {
        self.hyphenation = Some(options);
        self
    }

    /// Returns a vector of line break opportunities in the given text.
    pub fn line_break_opportunities(&self, text: &str) -> Vec<LineBreakOpportunity> {
        self.segmenter
            .segment_str(text)
            .map(|break_pos| LineBreakOpportunity {
                offset: break_pos,
                is_mandatory: text[..break_pos].chars().next_back().is_some_and(|c| {
                    matches!(
                        CodePointMapData::<LineBreak>::new().get(c),
                        LineBreak::MandatoryBreak
                            | LineBreak::CarriageReturn
                            | LineBreak::LineFeed
                            | LineBreak::NextLine
                    )
                }),
            })
            .collect()
    }

    /// Returns shaped-text segments where mandatory break characters are excluded
    /// from the segment range but preserved in `next_offset`.
    pub fn line_segments(&self, text: &str) -> Vec<LineSegment> {
        self.line_break_opportunities(text)
            .windows(2)
            .flat_map(|window| {
                let start = window[0].offset;
                let end = window[1].offset;
                let is_mandatory = window[1].is_mandatory;
                let segment_end = if is_mandatory {
                    trim_mandatory_break_suffix(text, start, end)
                } else {
                    end
                };
                let segment = LineSegment {
                    range: start..segment_end,
                    next_offset: end,
                    is_mandatory,
                    break_suffix: None,
                };
                self.hyphenated_segments(text, segment)
            })
            .collect()
    }

    fn hyphenated_segments(&self, text: &str, segment: LineSegment) -> Vec<LineSegment> {
        let Some(config) = self.hyphenation else {
            return vec![segment];
        };
        if segment.is_mandatory || segment.range.is_empty() {
            return vec![segment];
        }

        let segment_text = &text[segment.range.clone()];
        let Some((core_start, core_end)) = hyphenatable_word_bounds(segment_text) else {
            return vec![segment];
        };

        let core = &segment_text[core_start..core_end];
        if core.chars().count() < config.minimum_word_length {
            return vec![segment];
        }

        let syllables: Vec<&str> = hyphenate_bounded(
            core,
            config.language,
            config.minimum_prefix_length,
            config.minimum_suffix_length,
        )
        .collect();
        if syllables.len() <= 1 {
            return vec![segment];
        }

        let mut result = Vec::with_capacity(syllables.len());
        let mut word_offset = 0usize;
        for (idx, syllable) in syllables.iter().enumerate() {
            let is_last = idx + 1 == syllables.len();
            let start = if idx == 0 {
                segment.range.start
            } else {
                segment.range.start + core_start + word_offset
            };
            word_offset += syllable.len();
            let end = if is_last {
                segment.range.end
            } else {
                segment.range.start + core_start + word_offset
            };
            result.push(LineSegment {
                range: start..end,
                next_offset: if is_last { segment.next_offset } else { end },
                is_mandatory: false,
                break_suffix: (!is_last).then_some(LineBreakSuffix::Hyphen),
            });
        }

        result
    }
}

impl Default for LineBreaker {
    fn default() -> Self {
        Self::new()
    }
}

pub fn hyphenation_lang_from_tag(value: &str) -> Option<Lang> {
    let lower = value.trim().to_ascii_lowercase();
    let primary = lower
        .split(['-', '_'])
        .next()
        .filter(|part| part.len() == 2)?;
    Lang::from_iso(primary.as_bytes().try_into().ok()?)
}

fn hyphenatable_word_bounds(text: &str) -> Option<(usize, usize)> {
    let start = text.find(|ch: char| ch.is_alphabetic())?;
    let end = text
        .char_indices()
        .rev()
        .find(|&(_, ch)| ch.is_alphabetic())
        .map(|(idx, ch)| idx + ch.len_utf8())?;
    if start >= end {
        return None;
    }

    let core = &text[start..end];
    core.chars()
        .all(|ch| ch.is_alphabetic())
        .then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn break_on_whitespace() {
        let text = "The quick brown fox jumps over the lazy dog.";
        let linebreaker = LineBreaker::new();
        let breaks = linebreaker.line_break_opportunities(text);
        let segments: Vec<&str> = breaks
            .windows(2)
            .map(|w| &text[w[0].offset..w[1].offset])
            .collect();
        let expected = vec![
            "The ", "quick ", "brown ", "fox ", "jumps ", "over ", "the ", "lazy ", "dog.",
        ];
        assert_eq!(segments, expected);
    }

    #[test]
    fn break_on_newline() {
        let text = "Hello, \nWorld!";
        let linebreaker = LineBreaker::new();
        let breaks = linebreaker.line_break_opportunities(text);
        let expected = vec![
            LineBreakOpportunity {
                offset: 0,
                is_mandatory: false,
            },
            LineBreakOpportunity {
                offset: 8,
                is_mandatory: true,
            },
            LineBreakOpportunity {
                offset: 14,
                is_mandatory: false,
            },
        ];
        assert_eq!(breaks, expected);
    }

    #[test]
    fn line_segments_trim_newline_suffixes() {
        let text = "Hello, \nWorld!";
        let linebreaker = LineBreaker::new();
        let segments = linebreaker.line_segments(text);

        assert_eq!(segments.len(), 2);
        assert_eq!(&text[segments[0].range.clone()], "Hello, ");
        assert_eq!(segments[0].next_offset, 8);
        assert!(segments[0].is_mandatory);
        assert_eq!(segments[0].break_suffix, None);
        assert_eq!(&text[segments[1].range.clone()], "World!");
        assert_eq!(segments[1].next_offset, text.len());
        assert!(!segments[1].is_mandatory);
        assert_eq!(segments[1].break_suffix, None);
    }

    #[test]
    fn hyphenation_adds_discretionary_segments_to_long_latin_words() {
        let text = "antidisestablishmentarianism";
        let linebreaker =
            LineBreaker::new().with_hyphenation(HyphenationOptions::new(Lang::English, 8));
        let segments = linebreaker.line_segments(text);

        assert!(
            segments.len() > 1,
            "expected long word to be split into hyphenation segments, got {segments:?}"
        );
        for segment in segments.iter().take(segments.len() - 1) {
            assert_eq!(segment.break_suffix, Some(LineBreakSuffix::Hyphen));
            assert!(!segment.is_mandatory);
        }
        assert_eq!(segments.last().unwrap().break_suffix, None);

        let rebuilt = segments
            .iter()
            .map(|segment| &text[segment.range.clone()])
            .collect::<String>();
        assert_eq!(rebuilt, text);
    }

    #[test]
    fn hyphenation_does_not_invent_breaks_missing_from_the_patterns() {
        let text = "idols";
        let segments = LineBreaker::new()
            .with_hyphenation(HyphenationOptions::new(Lang::English, 5))
            .line_segments(text);

        assert_eq!(segments.len(), 1);
        assert_eq!(&text[segments[0].range.clone()], text);
        assert_eq!(segments[0].break_suffix, None);
    }

    #[test]
    fn configured_fragment_bounds_relax_language_defaults() {
        let text = "tower within";
        let segments = LineBreaker::new()
            .with_hyphenation(HyphenationOptions::new(Lang::English, 5).with_fragment_bounds(2, 2))
            .line_segments(text);
        let pieces = segments
            .iter()
            .map(|segment| &text[segment.range.clone()])
            .collect::<Vec<_>>();

        assert_eq!(pieces, ["tow", "er ", "with", "in"]);
        assert_eq!(segments[0].break_suffix, Some(LineBreakSuffix::Hyphen));
        assert_eq!(segments[2].break_suffix, Some(LineBreakSuffix::Hyphen));
    }

    #[test]
    fn japanese_break_on_characters() {
        let text = "吾輩は猫である。名前はまだない。";
        let linebreaker = LineBreaker::new();
        let breaks = linebreaker.line_break_opportunities(text);
        let segments: Vec<&str> = breaks
            .windows(2)
            .map(|w| &text[w[0].offset..w[1].offset])
            .collect();
        let expected = vec![
            "吾", "輩", "は", "猫", "で", "あ", "る。", "名", "前", "は", "ま", "だ", "な", "い。",
        ];
        assert_eq!(segments, expected);
    }

    #[test]
    fn mixed_language_breaks_01() {
        let text = "『シャイニング』（The Shining）は、スタンリー・キューブリックが製作・監督し、小説家のダイアン・ジョンソンと共同脚本を務めた、1980年公開のサイコロジカルホラー映画。";
        let linebreaker = LineBreaker::new();
        let breaks = linebreaker.line_break_opportunities(text);
        let segments: Vec<&str> = breaks
            .windows(2)
            .map(|w| &text[w[0].offset..w[1].offset])
            .collect();
        #[rustfmt::skip]
        let expected = vec![
            "『シャ", "イ", "ニ", "ン", "グ』", "（The ", "Shining）", "は、", "ス", "タ", "ン", "リー・", "キュー", "ブ", "リッ", "ク", "が", "製", "作・", "監", "督", "し、", "小", "説", "家", "の", "ダ", "イ", "ア", "ン・", "ジョ", "ン", "ソ", "ン", "と", "共", "同", "脚", "本", "を", "務", "め", "た、", "1980", "年", "公", "開", "の", "サ", "イ", "コ", "ロ", "ジ", "カ", "ル", "ホ", "ラー", "映", "画。"
        ];
        assert_eq!(segments, expected);
    }

}
