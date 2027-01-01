//! The languages, and how to tell which one a text is in.

/// Languages that can be told apart in writing. A translation can be into any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Chinese,
    English,
    Arabic,
    Dutch,
    French,
    German,
    Hindi,
    Italian,
    Japanese,
    Korean,
    Portuguese,
    Russian,
    Spanish,
    Swedish,
    Turkish,
    Vietnamese,
}

use Language::*;

/// With fewer words than this, letters alone do not tell French from English. Accents still can.
pub const FEW: usize = 4;
/// From this many words on, the guess is good enough to report a language that nobody asked for.
pub const MANY: usize = 8;

/// Characters that are written like this only in Japan: in the first level of JIS X 0208, but in neither GB 2312 nor Big5.
const JAPANESE_ONLY: &str = "\
    両乗亀亜仏仮価侭値倶倹働兎児円冨冴処凧凪剣剤剰労効勅勧勲匁匂単厳収呉呑呪咲唖啓喰営噛噺嚢団囲図圏圧堺\
    塀塁塩増壊壌壱売壷変奨妬姉姫娯嬢宍実寛対専尭峠峯嶋巌巣巻帯帰庁広廃廻廼弐弾従徳徴応恵悩悪惣懐戦戯戸戻\
    払抜択拝拠拡挙挿捜掲掻揺摂撃撹斉斎晩暁暦曽杢枠査柾栂栃栄栢桜桝桟梶梼椀椙椛検楕楳楽榊様樋権樫欝歓歩歯\
    歳歴殻毎気氷汚沢浄涙涜渇済渉渋渓満溌滝潅瀞瀬焔焼犠狛猟獣瑠産畑畠畳疎痩発皐県砕砿硲碁稲穂穏穐穣窓竃竜\
    竪笹箆篭籾粂粋粛粧経絵絶継続総緑縁縄縦繊繋繍聡聴脇脳臓舎舗舘艶苅荘菓蔵薗薫薬蛍蝋蝿衆袴裏覇覚覧観訳説\
    読諌謡譲讃讐賎賛贋転軽辺辻込逓遅遡郷酔醗醤醸釈鈎鉄鉢鉱銭鋭鋲鋳錬録鑓関閲闘陥険隠隣隷雑雫霊靭韮頚頬頴\
    頼顔顕駄駅駆駈騒験騨髄髪鮎鯵鰐鰯鴎鴫鴬鶏鹸麹麺麿黒黙齢\
";

/// What a text seems to be written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Known(Language),
    /// A script of none of the languages above.
    Other,
}

impl Language {
    pub const ALL: [Self; 16] = [
        Chinese, English, Arabic, Dutch, French, German, Hindi, Italian, Japanese, Korean, Portuguese, Russian,
        Spanish, Swedish, Turkish, Vietnamese,
    ];

    /// The short code from ISO 639-1, the name in English, and the name in Chinese, for requests in Chinese.
    fn names(self) -> [&'static str; 3] {
        match self {
            Chinese => ["zh", "Chinese", "中文"],
            English => ["en", "English", "英语"],
            Arabic => ["ar", "Arabic", "阿拉伯语"],
            Dutch => ["nl", "Dutch", "荷兰语"],
            French => ["fr", "French", "法语"],
            German => ["de", "German", "德语"],
            Hindi => ["hi", "Hindi", "印地语"],
            Italian => ["it", "Italian", "意大利语"],
            Japanese => ["ja", "Japanese", "日语"],
            Korean => ["ko", "Korean", "韩语"],
            Portuguese => ["pt", "Portuguese", "葡萄牙语"],
            Russian => ["ru", "Russian", "俄语"],
            Spanish => ["es", "Spanish", "西班牙语"],
            Swedish => ["sv", "Swedish", "瑞典语"],
            Turkish => ["tr", "Turkish", "土耳其语"],
            Vietnamese => ["vi", "Vietnamese", "越南语"],
        }
    }

    pub fn code(self) -> &'static str {
        self.names()[0]
    }

    pub fn name(self) -> &'static str {
        self.names()[1]
    }

    pub(crate) fn chinese_name(self) -> &'static str {
        self.names()[2]
    }

    /// Understands codes such as `de`, `DE` and `de-AT`, and the English names.
    pub fn from_code(code: &str) -> Option<Self> {
        let short = code.split(['-', '_']).next().unwrap_or(code);
        Self::ALL
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(short) || l.name().eq_ignore_ascii_case(code))
    }

    /// Whether plain drawing from left to right is enough. Arabic and Hindi need more.
    pub fn can_be_shown(self) -> bool {
        !matches!(self, Arabic | Hindi)
    }

    /// The language of `text`. Most scripts belong to one language. Among the languages with Latin letters, those in
    /// `expected` are found in shorter texts. Others need the number of words in `enough`, and with fewer it is English.
    pub fn of(text: &str, expected: &[Self], enough: usize) -> Source {
        let (mut latin, mut chinese, mut kana, mut others, mut unknown) = (0, 0, 0, [0; 4], 0);
        for c in text.chars().filter(|c| c.is_alphabetic()) {
            match c {
                '\u{0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => latin += 1,
                '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' => chinese += 1,
                '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}' => kana += 1,
                '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7ff}' => others[0] += 1,
                '\u{400}'..='\u{52f}' => others[1] += 1,
                '\u{600}'..='\u{77f}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' => others[2] += 1,
                '\u{900}'..='\u{97f}' => others[3] += 1,
                _ => unknown += 1,
            }
        }
        // Japanese mixes its own letters with Chinese characters, so a third is enough.
        let foreign: usize = kana + unknown + others.iter().sum::<usize>();
        if foreign * 2 > latin + chinese {
            let scripts = [
                (kana, Japanese),
                (others[0], Korean),
                (others[1], Russian),
                (others[2], Arabic),
                (others[3], Hindi),
            ];
            return match scripts.into_iter().max_by_key(|s| s.0) {
                Some((count, language)) if count > unknown => Source::Known(language),
                _ => Source::Other,
            };
        }
        // A Chinese character counts as much as a word in Latin letters, so a Chinese sentence with a few English names
        // is still Chinese.
        let words = || {
            text.split(|c: char| !c.is_alphabetic())
                .filter(|w| w.chars().any(|c| c < '\u{3000}'))
        };
        let count = words().count();
        if chinese > 0 && chinese >= count {
            let japanese = text.chars().any(|c| JAPANESE_ONLY.contains(c));
            return Source::Known(if japanese { Japanese } else { Chinese });
        }
        let accents = text
            .chars()
            .any(|c| matches!(c, '\u{bf}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' | '¡'));
        let guess = latin_language(text);
        let sure = count
            >= if expected.contains(&guess) && accents {
                1
            } else if expected.contains(&guess) {
                FEW
            } else if accents {
                enough.min(FEW)
            } else {
                enough
            };
        Source::Known(if sure { guess } else { English })
    }

    /// The language to translate something into that is in `source`. Everything is translated into the first language of
    /// the reader, and that one into the second.
    pub fn target(source: Source, [first, second]: [Self; 2]) -> Self {
        if source == Source::Known(first) { second } else { first }
    }
}

fn latin_language(text: &str) -> Language {
    use whichlang::Lang;
    match whichlang::detect_language(text) {
        Lang::Nld => Dutch,
        Lang::Fra => French,
        Lang::Deu => German,
        Lang::Ita => Italian,
        Lang::Por => Portuguese,
        Lang::Spa => Spanish,
        Lang::Swe => Swedish,
        Lang::Tur => Turkish,
        Lang::Vie => Vietnamese,
        _ => English,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Source {
        Language::of(text, &[], MANY)
    }

    #[test]
    fn tells_chinese_from_english() {
        for text in [
            "这把剑怎么升级？",
            "在 Steam 里买 Stellar Blade 的 DLC",
            "伊芙",
            "𠮷野家",
            "这把剑叫 Ω",
        ] {
            assert_eq!(of(text), Source::Known(Chinese), "{text}");
        }
        for text in [
            "Nanosuit",
            "The word 剑 means sword in Chinese",
            "“の” is a Japanese letter",
            "café naïve",
            "42",
            "",
        ] {
            assert_eq!(of(text), Source::Known(English), "{text}");
        }
    }

    #[test]
    fn scripts_give_the_language() {
        for (text, language) in [
            ("日本語のテキストです", Japanese),
            ("この剣はどこで買えますか", Japanese),
            ("ﾒﾆｭｰ", Japanese),
            ("攻撃力", Japanese),
            ("한국어", Korean),
            ("Привет, мир", Russian),
            ("مرحبا بالعالم", Arabic),
            ("नमस्ते दुनिया", Hindi),
        ] {
            assert_eq!(of(text), Source::Known(language), "{text}");
        }
        assert_eq!(of("Γεια σου κόσμε"), Source::Other);
    }

    #[test]
    fn latin_letters_are_english_unless_there_is_enough_to_tell() {
        let french = "Vous ne pouvez pas enregistrer la partie pendant un combat";
        assert_eq!(of(french), Source::Known(French));
        assert_eq!(of("la partie pendant un combat"), Source::Known(English));
        assert_eq!(
            Language::of("la partie pendant un combat", &[French], MANY),
            Source::Known(French)
        );
        assert_eq!(
            Language::of("Nanosuit", &[French, Spanish, German], MANY),
            Source::Known(English)
        );
        assert_eq!(Language::of("¿Dónde está?", &[Spanish], MANY), Source::Known(Spanish));
        for (text, enough, language) in [
            ("Wo ist der Bahnhof?", FEW, German),
            ("Guten Morgen", FEW, English),
            ("Guten Morgen", 1, German),
            ("42", 1, English),
        ] {
            assert_eq!(Language::of(text, &[], enough), Source::Known(language), "{text}");
        }
    }

    #[test]
    fn every_language_has_a_target() {
        for (source, readers, target) in [
            (Chinese, [Chinese, English], English),
            (English, [Chinese, English], Chinese),
            (Japanese, [Chinese, English], Chinese),
            (English, [German, English], German),
            (Chinese, [German, English], German),
            (English, [English, Spanish], Spanish),
        ] {
            assert_eq!(Language::target(Source::Known(source), readers), target);
        }
        assert_eq!(Language::target(Source::Other, [English, Chinese]), English);
        assert!(
            Language::ALL
                .iter()
                .enumerate()
                .all(|(n, &l)| l as usize == n && Language::from_code(l.code()) == Some(l))
        );
    }
}
