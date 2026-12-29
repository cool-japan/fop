//! Fonts for the characters that the fonts of a text lack

use crate::events::GLYPH_MISSING;
use crate::matching::Style;
use crate::request::excerpt;
use crate::{
    ChosenFonts, FaceId, FaceRecord, FontKey, FontSetView, LanguageTag, Origin, StandardFonts,
};
use fop_context::{Context, Event, Severity};
use fop_types::font_metrics::{is_bold, is_invisible, StandardFont, StandardGlyph};
use fop_types::StopReason;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::{Mutex, OnceLock, PoisonError};
use unicode_normalization::UnicodeNormalization;
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// Characters without a glyph that are reported one by one for a request
const MAX_REPORTED: usize = 20;
/// Clusters whose font is remembered for a request and one form of Han characters
const MAX_REMEMBERED: usize = 1 << 16;
/// Longest cluster that is looked at as it is. The stream-safe format of Unicode
/// (UAX #15) allows 30 marks in a row, and no real text has as many.
const MAX_CLUSTER: usize = 32;
/// Characters of a cluster that an event shows
const MAX_SHOWN: usize = 8;

/// The forms in which Han characters are drawn
///
/// The faces of a pan-CJK font cover the same characters with different forms, so
/// only the language can tell which face is right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HanForms {
    /// Japanese
    Japanese,
    /// Chinese as in mainland China and Singapore
    SimplifiedChinese,
    /// Chinese as in Taiwan
    TraditionalChinese,
    /// Chinese as in Hong Kong and Macao
    HongKongChinese,
    /// Korean
    Korean,
}

impl HanForms {
    /// The forms for a text: those of its language if that is Japanese, Chinese or
    /// Korean, and else what the characters of the paragraph suggest. Kana mean
    /// Japanese, Hangul without kana Korean, Bopomofo traditional Chinese.
    ///
    /// Han characters alone count as Japanese; Chinese documents have to say what
    /// their language is.
    #[must_use = "the result should be used"]
    pub fn of(language: Option<&LanguageTag>, paragraph: &str) -> Self {
        if let Some(forms) = language.and_then(Self::of_language) {
            return forms;
        }
        // No East Asian letter is before U+1100.
        let mut found = Self::Japanese;
        for script in paragraph.chars().filter(|&c| c >= '\u{1100}') {
            match script.script() {
                Script::Hiragana | Script::Katakana => return Self::Japanese,
                Script::Hangul => found = Self::Korean,
                Script::Bopomofo if found == Self::Japanese => found = Self::TraditionalChinese,
                _ => {}
            }
        }
        found
    }

    /// The forms for a language, or `None` if it is not written with Han characters
    #[must_use = "the result should be used"]
    pub fn of_language(language: &LanguageTag) -> Option<Self> {
        Some(match language.language() {
            "ja" | "jpn" => Self::Japanese,
            "ko" | "kor" => Self::Korean,
            "yue" => Self::HongKongChinese,
            "zh" | "zho" | "chi" | "cmn" => match (language.script(), language.country()) {
                (Some("Hans"), _) => Self::SimplifiedChinese,
                (_, Some("HK" | "MO")) => Self::HongKongChinese,
                (Some("Hant"), _) | (_, Some("TW")) => Self::TraditionalChinese,
                _ => Self::SimplifiedChinese,
            },
            _ => return None,
        })
    }

    /// Families to try, without and with serifs
    fn families(self) -> [&'static [&'static str]; 2] {
        match self {
            Self::Japanese => [
                &[
                    "Noto Sans CJK JP",
                    "Noto Sans JP",
                    "Source Han Sans",
                    "Source Han Sans JP",
                    "IPAexGothic",
                    "IPAGothic",
                    "TakaoGothic",
                    "VL Gothic",
                    "Hiragino Sans",
                    "Yu Gothic",
                    "Meiryo",
                    "MS Gothic",
                ],
                &[
                    "Noto Serif CJK JP",
                    "Noto Serif JP",
                    "Source Han Serif",
                    "Source Han Serif JP",
                    "IPAexMincho",
                    "IPAMincho",
                    "TakaoMincho",
                    "Hiragino Mincho ProN",
                    "Yu Mincho",
                    "MS Mincho",
                ],
            ],
            Self::SimplifiedChinese => [
                &[
                    "Noto Sans CJK SC",
                    "Noto Sans SC",
                    "Source Han Sans SC",
                    "Source Han Sans CN",
                    "WenQuanYi Zen Hei",
                    "WenQuanYi Micro Hei",
                    "PingFang SC",
                    "Microsoft YaHei",
                    "SimHei",
                ],
                &[
                    "Noto Serif CJK SC",
                    "Noto Serif SC",
                    "Source Han Serif SC",
                    "Source Han Serif CN",
                    "Songti SC",
                    "SimSun",
                ],
            ],
            Self::TraditionalChinese => [
                &[
                    "Noto Sans CJK TC",
                    "Noto Sans TC",
                    "Source Han Sans TC",
                    "Source Han Sans TW",
                    "PingFang TC",
                    "Microsoft JhengHei",
                ],
                &[
                    "Noto Serif CJK TC",
                    "Noto Serif TC",
                    "Source Han Serif TC",
                    "Source Han Serif TW",
                    "Songti TC",
                    "PMingLiU",
                ],
            ],
            Self::HongKongChinese => [
                &[
                    "Noto Sans CJK HK",
                    "Noto Sans HK",
                    "Source Han Sans HC",
                    "Source Han Sans HK",
                    "PingFang HK",
                    "Noto Sans CJK TC",
                    "Noto Sans TC",
                    "Microsoft JhengHei",
                ],
                &[
                    "Noto Serif CJK HK",
                    "Noto Serif HK",
                    "Source Han Serif HC",
                    "Source Han Serif HK",
                    "MingLiU_HKSCS",
                    "Noto Serif CJK TC",
                    "Noto Serif TC",
                ],
            ],
            Self::Korean => [
                &[
                    "Noto Sans CJK KR",
                    "Noto Sans KR",
                    "Source Han Sans K",
                    "Source Han Sans KR",
                    "NanumGothic",
                    "Apple SD Gothic Neo",
                    "Malgun Gothic",
                ],
                &[
                    "Noto Serif CJK KR",
                    "Noto Serif KR",
                    "Source Han Serif K",
                    "Source Han Serif KR",
                    "NanumMyeongjo",
                    "AppleMyungjo",
                    "Batang",
                ],
            ],
        }
    }
}

/// The font for a part of a text
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontRun {
    /// Bytes of the text
    pub range: Range<usize>,
    /// The font. For a [`FontKey::Standard`], [`StandardFont::glyph`] gives the
    /// glyph of each character.
    pub font: FontKey,
    /// No font has these characters. `font` is the first one of the request then,
    /// and a mark has to be painted.
    pub missing: bool,
}

/// What a request has found out about missing characters so far
#[derive(Debug, Default)]
pub(crate) struct Fallback {
    /// All faces, best first
    order: OnceLock<Vec<FaceId>>,
    /// The font for a cluster that the fonts of the request lack, by [`HanForms`]
    remembered: Mutex<[HashMap<Box<str>, Option<FontKey>>; 5]>,
    reported: Mutex<BTreeSet<String>>,
}

/// The text around a cluster, as far as it matters for the font
#[derive(Clone, Copy)]
struct Surroundings {
    forms: HanForms,
    previous: Option<FontKey>,
}

impl FontSetView {
    /// Divides a text into parts with one font each.
    ///
    /// `previous` is the font of the text before, if that has the same style. It
    /// keeps punctuation in the font of its sentence.
    ///
    /// For every grapheme cluster, so that accents stay with their letter, the
    /// font is the first of these that has all its characters:
    ///
    /// 1. the fonts of the request,
    /// 2. for spaces, punctuation and marks, the font of the cluster before,
    /// 3. the standard fonts, among them Symbol and ZapfDingbats,
    /// 4. the families for the language that the caller set, then, for East Asian
    ///    characters, a built-in list by language,
    /// 5. any other font: those of the caller first, then the one that was made with the
    ///    widths of the standard font, then by likeness: pitch, serifs and style.
    ///
    /// If a standard font lacks a letter of a word, the whole word gets the first of its
    /// fonts that has all of it.
    ///
    /// Characters for private use mean something in one font only, so they are
    /// not taken from fonts of the system unless the request names them.
    ///
    /// # Errors
    ///
    /// Fails only if the job is stopped.
    pub fn font_runs(
        &self,
        ctx: &Context,
        fonts: &ChosenFonts,
        text: &str,
        forms: HanForms,
        previous: Option<FontKey>,
    ) -> Result<Vec<FontRun>, StopReason> {
        let mut clusters: Vec<FontRun> = Vec::new();
        let mut around = Surroundings { forms, previous };
        let mut word = Word::default();
        for (start, cluster) in text.grapheme_indices(true) {
            ctx.checkpoint()?;
            let range = start..start + cluster.len();
            // Any number of marks can follow a letter, and each font would be asked
            // for all of them.
            let shortened: String;
            let cluster = if cluster.chars().nth(MAX_CLUSTER).is_some() {
                shortened = without_repetitions(cluster);
                &shortened
            } else {
                cluster
            };
            let found = self.font_for(fonts, cluster, around);
            if found.is_none() {
                self.report_missing(ctx, fonts, cluster)?;
            }
            around.previous = found.or(around.previous);
            let (font, missing) = (found.unwrap_or(fonts.primary()), found.is_none());
            let script = word_script(cluster).filter(|_| !missing);
            if script != word.script {
                self.unite(fonts, text, word, &mut clusters);
                word = Word {
                    start: clusters.len(),
                    script,
                };
            }
            clusters.push(FontRun {
                range,
                font,
                missing,
            });
        }
        self.unite(fonts, text, word, &mut clusters);
        clusters.dedup_by(|next, run| {
            let is_same = run.font == next.font && run.missing == next.missing;
            if is_same {
                run.range.end = next.range.end;
            }
            is_same
        });
        Ok(clusters)
    }

    /// Gives all of a word one font if the standard font of the request lacks a letter of
    /// it: there is another one that looks the same. Fonts of the caller keep what they have.
    fn unite(&self, fonts: &ChosenFonts, text: &str, word: Word, clusters: &mut [FontRun]) {
        let Some(word) = clusters
            .get_mut(word.start..)
            .filter(|_| word.script.is_some())
        else {
            return;
        };
        let first = word.first().map(|run| run.font);
        if word.iter().all(|run| Some(run.font) == first) {
            return;
        }
        let mut found: Vec<FontKey> = Vec::new();
        for run in word.iter() {
            if !found.contains(&run.font) {
                found.push(run.font);
            }
        }
        let is_own = |font: &FontKey| fonts.fonts().contains(font);
        let is_chosen = |font: &FontKey| is_own(font) && matches!(font, FontKey::Face(_));
        if found.iter().all(is_own) || found.iter().any(is_chosen) {
            return;
        }
        let shows = |font: &FontKey| {
            let own = fonts.fonts().contains(font);
            let mut clusters = word.iter().filter_map(|run| text.get(run.range.clone()));
            clusters.all(|cluster| self.shows(*font, cluster, own))
        };
        // The substitute of a standard font has more letters than Symbol.
        let companion = self.companion(fonts).map(FontKey::Face);
        let all = found.iter().copied().chain(companion).find(shows);
        if let Some(font) = all {
            word.iter_mut().for_each(|run| run.font = font);
        }
    }

    fn font_for(
        &self,
        fonts: &ChosenFonts,
        cluster: &str,
        around: Surroundings,
    ) -> Option<FontKey> {
        // Joiners and marks of direction must not divide a word.
        if cluster.chars().all(is_invisible) {
            return Some(around.previous.unwrap_or(fonts.primary()));
        }
        let mut own = fonts.fonts().iter().copied();
        if let Some(font) = own.find(|&font| self.shows(font, cluster, true)) {
            return Some(font);
        }
        let mut scripts = cluster.chars().map(|c| c.script());
        if scripts.all(|script| matches!(script, Script::Common | Script::Inherited)) {
            if let Some(font) = around.previous.filter(|&f| self.shows(f, cluster, true)) {
                return Some(font);
            }
        }
        let forms = around.forms as usize;
        let remembered = || {
            let memory = &fonts.fallback.remembered;
            memory.lock().unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(&font) = remembered()[forms].get(cluster) {
            return font;
        }
        // Not under the lock, because this can read font files.
        let font = self.search(fonts, cluster, around.forms);
        let memory = &mut remembered()[forms];
        if memory.len() < MAX_REMEMBERED && cluster.len() <= 4 * MAX_CLUSTER {
            memory.insert(cluster.into(), font);
        }
        font
    }

    /// Steps 3 to 5
    fn search(&self, fonts: &ChosenFonts, cluster: &str, forms: HanForms) -> Option<FontKey> {
        // The standard fonts would show the space of Japanese paragraphs, which is
        // one em wide, as a narrow one.
        let wide_space = cluster == "\u{3000}";
        if !wide_space {
            if let Some(font) = self.standard_for(fonts, cluster) {
                return Some(font);
            }
        }
        let face = self
            .by_language(fonts, cluster, forms)
            .or_else(|| self.any_face(fonts, cluster));
        face.map(FontKey::Face)
            .or_else(|| self.standard_for(fonts, cluster).filter(|_| wide_space))
    }

    /// Whether a font shows all characters of a cluster. `shaped` takes into
    /// account what shaping does with the fonts of a request.
    fn shows(&self, font: FontKey, cluster: &str, shaped: bool) -> bool {
        match font {
            FontKey::Standard(font) => cluster
                .chars()
                .all(|c| is_invisible(c) || font.own_glyph(plain_space(c)).is_some()),
            FontKey::Face(id) => {
                let Some(coverage) = self.set().record(id).map(FaceRecord::coverage) else {
                    return false;
                };
                let has = |c| {
                    let c = plain_space(c);
                    is_invisible(c) || coverage.contains(c) || shaped && coverage.shows(c)
                };
                // Shaping combines a letter with its accent, or divides them.
                cluster.chars().all(has) || cluster.nfc().all(has) || cluster.nfd().all(has)
            }
        }
    }

    /// Step 3: the standard font that is most similar to the request, or the font
    /// from which it takes the character, such as Symbol
    fn standard_for(&self, fonts: &ChosenFonts, cluster: &str) -> Option<FontKey> {
        let base = self.similar_standard(fonts);
        let text = text_font(base, fonts);
        if self.policy().standard_fonts == StandardFonts::MustEmbed {
            let candidates = [base, text, StandardFont::Symbol, StandardFont::ZapfDingbats];
            return candidates
                .into_iter()
                .filter_map(|font| self.compatible(font).map(FontKey::Face))
                .find(|&font| self.shows(font, cluster, false));
        }
        let mut found = None;
        for c in cluster.chars() {
            // `text` keeps the weight and the slant that Symbol does not have.
            let glyph = base.own_glyph(c).unwrap_or_else(|| text.glyph(c));
            match glyph {
                StandardGlyph::Nothing => {}
                StandardGlyph::Painted { font, .. } if found.is_none_or(|f| f == font) => {
                    found = Some(font);
                }
                _ => return None,
            }
        }
        found.map(FontKey::Standard)
    }

    fn similar_standard(&self, fonts: &ChosenFonts) -> StandardFont {
        let own = fonts.fonts().iter().find_map(|font| match font {
            FontKey::Standard(font) => Some(*font),
            FontKey::Face(_) => None,
        });
        own.unwrap_or_else(|| {
            let request = fonts.request();
            let family = if self.has_serifs(fonts) {
                "serif"
            } else {
                "sans-serif"
            };
            let slanted = request.slant.is_slanted();
            StandardFont::named(family, is_bold(request.weight), slanted)
                .unwrap_or(StandardFont::Helvetica)
        })
    }

    /// Whether the first font has serifs. Courier counts as a font without them,
    /// because its companions in other scripts have none.
    fn has_serifs(&self, fonts: &ChosenFonts) -> bool {
        match fonts.primary() {
            FontKey::Standard(font) => font.is_serif() && !font.is_fixed_pitch(),
            FontKey::Face(id) => self
                .set()
                .record(id)
                .and_then(|face| face.serif)
                .unwrap_or(false),
        }
    }

    /// Step 4
    fn by_language(&self, fonts: &ChosenFonts, cluster: &str, forms: HanForms) -> Option<FaceId> {
        let style = Style::of(fonts.request());
        let find = |name: &str| {
            self.quietly(name, style)
                .filter(|&id| self.shows(FontKey::Face(id), cluster, false))
        };
        let script = cluster.chars().find_map(east_asian_script);
        let language = fonts.request().language.as_ref();
        let wanted = |tag: &LanguageTag| match (script, HanForms::of_language(tag)) {
            (Some(_), Some(tag)) => tag == forms,
            _ => language.is_some_and(|language| language.language() == tag.language()),
        };
        if let Some(id) = self.set().fallbacks(wanted).find_map(find) {
            return Some(id);
        }
        let serifs = usize::from(self.has_serifs(fonts));
        let lists: &[HanForms] = match script? {
            Script::Hangul => &[HanForms::Korean],
            Script::Hiragana | Script::Katakana => &[forms, HanForms::Japanese],
            _ => &[forms],
        };
        lists.iter().find_map(|forms| {
            let families = forms.families();
            let preferred = families[serifs].iter().chain(families[1 - serifs]);
            preferred.copied().find_map(find)
        })
    }

    /// Step 5
    fn any_face(&self, fonts: &ChosenFonts, cluster: &str) -> Option<FaceId> {
        let private = cluster.chars().any(is_private);
        let order = fonts.fallback.order.get_or_init(|| self.order(fonts));
        order.iter().copied().find(|&id| {
            let origin = self.set().record(id).map(|face| face.origin);
            !(private && origin == Some(Origin::System))
                && self.shows(FontKey::Face(id), cluster, false)
        })
    }

    /// The face that takes the place of the standard font like the request where that has to
    /// be in the output. It looks the same and has more letters.
    fn companion(&self, fonts: &ChosenFonts) -> Option<FaceId> {
        let font = text_font(self.similar_standard(fonts), fonts);
        let style = Style::of(fonts.request());
        let usual = match font {
            _ if font.is_fixed_pitch() => "Courier New",
            _ if font.is_serif() => "Times New Roman",
            _ => "Arial",
        };
        self.compatible(font).or_else(|| self.quietly(usual, style))
    }

    /// All usable faces: those that the caller added first, so that the result
    /// depends on the machine as little as possible; then the companion of the standard
    /// font, and the others by pitch, serifs, style and name.
    fn order(&self, fonts: &ChosenFonts) -> Vec<FaceId> {
        let style = Style::of(fonts.request());
        let serifs = self.has_serifs(fonts);
        let is_fixed = match fonts.primary() {
            FontKey::Standard(font) => font.is_fixed_pitch(),
            FontKey::Face(id) => {
                let face = self.set().record(id);
                face.is_some_and(|face| face.fixed_pitch == Some(true))
            }
        };
        let companion = self.companion(fonts);
        let mut order: Vec<_> = self
            .set()
            .faces()
            .filter(|(_, face)| self.may_use(face) && !face.is_placeholder())
            .map(|(id, face)| {
                let system = face.origin == Origin::System;
                // A face that does not say what it is comes after those that are right.
                let kind = (
                    (face.fixed_pitch == Some(true)) != is_fixed,
                    match face.serif {
                        Some(own) if own == serifs => 0,
                        None => 1,
                        Some(_) => 2,
                    },
                );
                let place = (system, companion != Some(id), kind);
                let name = face.families.first();
                ((place, style.distance(face), name, id), id)
            })
            .collect();
        order.sort_by(|a, b| a.0.cmp(&b.0));
        order.into_iter().map(|(_, id)| id).collect()
    }

    fn report_missing(
        &self,
        ctx: &Context,
        fonts: &ChosenFonts,
        cluster: &str,
    ) -> Result<(), StopReason> {
        let count = {
            let reported = &fonts.fallback.reported;
            let mut reported = reported.lock().unwrap_or_else(PoisonError::into_inner);
            if reported.len() > MAX_REPORTED || !reported.insert(cluster.to_owned()) {
                return Ok(());
            }
            reported.len()
        };
        let families = fonts.request().family_list();
        let families = excerpt(&families);
        let event = if count > MAX_REPORTED {
            let message = format!(
                "more than {MAX_REPORTED} characters of text in \"{families}\" have no glyph in \
                 any font; the others are not reported"
            );
            Event::new(GLYPH_MISSING, Severity::Warning, message)
                .with_param("subject", format!("other characters in {families}"))
        } else {
            let shown = match cluster.char_indices().nth(MAX_SHOWN) {
                Some((end, _)) => &cluster[..end],
                None => cluster,
            };
            let mut codes: Vec<String> = shown
                .chars()
                .map(|c| format!("U+{:04X}", u32::from(c)))
                .collect();
            if shown.len() < cluster.len() {
                codes.push("...".into());
            }
            let code = codes.join(" ");
            let message = format!(
                "no font has a glyph for \"{}\" ({code}) of text in \"{families}\"",
                shown.escape_debug()
            );
            // The first parameter tells events apart: one per character and request.
            Event::new(GLYPH_MISSING, Severity::Warning, message)
                .with_param("subject", format!("{code} in {families}"))
                .with_param("character", shown)
                .with_param("code", code)
        };
        ctx.report(event.with_param("families", families.into_owned()))
    }
}

/// Some clusters of one script
#[derive(Clone, Copy, Default)]
struct Word {
    /// The number of the first one
    start: usize,
    /// `None` for what has no letters
    script: Option<Script>,
}

/// The script of a letter, if it is one that is written in words
fn word_script(cluster: &str) -> Option<Script> {
    // Most texts are nothing else, and looking up each letter takes a while.
    if let [byte] = cluster.as_bytes() {
        return byte.is_ascii_alphabetic().then_some(Script::Latin);
    }
    let mut letters = cluster.chars().filter(|c| c.is_alphabetic());
    let script = letters.next()?.script();
    let is_other = matches!(script, Script::Common | Script::Inherited | Script::Unknown)
        || cluster.chars().find_map(east_asian_script).is_some();
    (!is_other).then_some(script)
}

/// The font itself, or the sans-serif one in the style of the request in the place of a
/// font of symbols
fn text_font(font: StandardFont, fonts: &ChosenFonts) -> StandardFont {
    let request = fonts.request();
    let named = || {
        let is_slanted = request.slant.is_slanted();
        StandardFont::named("sans-serif", is_bold(request.weight), is_slanted)
    };
    let text = font.is_symbolic().then(named).flatten();
    text.unwrap_or(font)
}

/// The characters of a cluster in the order in which they first appear
fn without_repetitions(cluster: &str) -> String {
    let mut seen = HashSet::new();
    cluster.chars().filter(|&c| seen.insert(c)).collect()
}

/// Tabs and line ends that are still in a text count as spaces.
fn plain_space(c: char) -> char {
    match c {
        '\t' | '\n' | '\r' => ' ',
        _ => c,
    }
}

fn is_private(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFD}')
}

/// The script of an East Asian character. Those that several scripts share, such
/// as `、` and full-width digits, count as Han.
fn east_asian_script(c: char) -> Option<Script> {
    match c.script() {
        script @ (Script::Han
        | Script::Hiragana
        | Script::Katakana
        | Script::Hangul
        | Script::Bopomofo) => Some(script),
        Script::Common | Script::Latin
            if matches!(c,
                '\u{2E80}'..='\u{33FF}'
                | '\u{FE30}'..='\u{FE4F}'
                | '\u{FF00}'..='\u{FFEF}') =>
        {
            Some(Script::Han)
        }
        _ => None,
    }
}
