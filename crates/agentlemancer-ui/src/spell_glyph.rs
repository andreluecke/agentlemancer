//! The one rule a Spell file's `glyph` is judged by (ADR-0058; Q41, G17).
//!
//! A glyph is exactly one user-perceived character that draws in one or two cells after the variation
//! selectors U+FE0E and U+FE0F are removed. Grapheme count and width alone accept a ZWJ family, a flag,
//! a skin-tone sequence and a tab, so those are refused by code point first. There is no emoji
//! whitelist: any other single grapheme of width 1 or 2 is accepted, combining sequences included.

use agentlemancer_core::spell::catalog::{GlyphCells, GlyphRefusal, SpellGlyph};
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;

/// Judges an authored `glyph`: `Ok` is the drawable, normalized glyph and its cells.
///
/// # Errors
///
/// The [`GlyphRefusal`] of the first rule (in order) the text breaks.
pub fn judge_glyph(raw: &str) -> Result<SpellGlyph, GlyphRefusal> {
    if raw.is_empty() {
        return Err(GlyphRefusal::Empty);
    }
    let stripped: String = raw
        .chars()
        .filter(|ch| !matches!(ch, '\u{fe0e}' | '\u{fe0f}'))
        .collect();
    if stripped.is_empty() {
        return Err(GlyphRefusal::ZeroWidth);
    }
    if stripped.chars().any(char::is_control) {
        return Err(GlyphRefusal::Control);
    }
    if stripped.chars().any(char::is_whitespace) {
        return Err(GlyphRefusal::Whitespace);
    }
    if stripped.contains('\u{200d}') {
        return Err(GlyphRefusal::Zwj);
    }
    if stripped
        .chars()
        .any(|ch| matches!(ch, '\u{1f1e6}'..='\u{1f1ff}' | '\u{e0020}'..='\u{e007f}'))
    {
        return Err(GlyphRefusal::Flag);
    }
    if stripped
        .chars()
        .any(|ch| matches!(ch, '\u{1f3fb}'..='\u{1f3ff}'))
    {
        return Err(GlyphRefusal::SkinTone);
    }
    let graphemes = stripped.graphemes(true).count();
    if graphemes != 1 {
        return Err(GlyphRefusal::Several(graphemes));
    }
    match Span::raw(stripped.as_str()).width() {
        0 => Err(GlyphRefusal::ZeroWidth),
        1 => Ok(SpellGlyph::judged(stripped, GlyphCells::One)),
        2 => Ok(SpellGlyph::judged(stripped, GlyphCells::Two)),
        wide => Err(GlyphRefusal::Wide(wide)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(raw: &str) -> (String, GlyphCells) {
        match judge_glyph(raw) {
            Ok(glyph) => (glyph.as_str().to_owned(), glyph.cells()),
            Err(why) => panic!("{raw:?}: {why:?}"),
        }
    }

    #[test]
    fn the_measured_accepted_samples() {
        assert_eq!(ok("🔥"), ("🔥".to_owned(), GlyphCells::Two));
        assert_eq!(ok("❄\u{fe0f}"), ("❄".to_owned(), GlyphCells::One));
        assert_eq!(ok("❄"), ("❄".to_owned(), GlyphCells::One));
        assert_eq!(ok("⎈\u{fe0e}"), ("⎈".to_owned(), GlyphCells::One));
        assert_eq!(ok("✧"), ("✧".to_owned(), GlyphCells::One));
        assert_eq!(ok("e\u{301}"), ("e\u{301}".to_owned(), GlyphCells::One));
        assert_eq!(ok("漢"), ("漢".to_owned(), GlyphCells::Two));
    }

    #[test]
    fn each_refusal_is_named_by_its_own_rule() {
        let refused = |raw: &str| judge_glyph(raw).err();
        assert_eq!(refused(""), Some(GlyphRefusal::Empty));
        assert_eq!(refused("\u{fe0f}"), Some(GlyphRefusal::ZeroWidth));
        assert_eq!(refused("\u{200b}"), Some(GlyphRefusal::ZeroWidth));
        assert_eq!(refused("\t"), Some(GlyphRefusal::Control));
        assert_eq!(refused(" "), Some(GlyphRefusal::Whitespace));
        assert_eq!(refused("a b"), Some(GlyphRefusal::Whitespace));
        assert_eq!(refused("👨\u{200d}👩\u{200d}👧"), Some(GlyphRefusal::Zwj));
        assert_eq!(refused("🇩🇪"), Some(GlyphRefusal::Flag));
        assert_eq!(refused("👍🏽"), Some(GlyphRefusal::SkinTone));
        assert_eq!(refused("ab"), Some(GlyphRefusal::Several(2)));
        assert_eq!(refused("a\u{200b}"), Some(GlyphRefusal::Several(2)));
    }

    #[test]
    fn a_subdivision_flag_is_a_flag_at_both_ends_of_the_tag_range() {
        let england = "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}";
        assert_eq!(judge_glyph(england).err(), Some(GlyphRefusal::Flag));
        for tag in ['\u{e0020}', '\u{e007f}'] {
            assert_eq!(
                judge_glyph(&format!("🏴{tag}")).err(),
                Some(GlyphRefusal::Flag),
                "{tag:?}"
            );
        }
    }

    #[test]
    fn every_skin_tone_modifier_is_refused_alone_and_after_a_base() {
        for modifier in [
            '\u{1f3fb}',
            '\u{1f3fc}',
            '\u{1f3fd}',
            '\u{1f3fe}',
            '\u{1f3ff}',
        ] {
            assert_eq!(
                judge_glyph(&format!("👍{modifier}")).err(),
                Some(GlyphRefusal::SkinTone),
                "after a base: {modifier:?}"
            );
            assert_eq!(
                judge_glyph(&modifier.to_string()).err(),
                Some(GlyphRefusal::SkinTone),
                "alone: {modifier:?}"
            );
        }
    }

    #[test]
    fn a_keycap_and_a_hangul_syllable_are_one_character() {
        assert_eq!(ok("1\u{fe0f}\u{20e3}").1, GlyphCells::One);
        assert_eq!(ok("\u{1112}\u{1161}\u{11ab}").1, GlyphCells::Two);
    }
}
