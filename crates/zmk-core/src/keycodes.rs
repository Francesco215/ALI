//! The ZMK keycode catalogue (`data/zmk-keycodes.json`): lookup by alias,
//! ranked search for the inspector's search box, and the mapping from a GPUI
//! keystroke to a ZMK `&kp` parameter for press-to-assign.

use serde::Deserialize;
use std::collections::HashMap;

const KEYCODES_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../data/zmk-keycodes.json"
));

/// One keycode of the catalogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keycode {
    /// First is the canonical/longest name, others are aliases. The pseudo
    /// aliases of the data file that document modifier functions (`LC(code)`,
    /// `LS(code)`, ...) are dropped at load: they are not valid `&kp`
    /// parameters on their own.
    pub names: Vec<String>,
    pub description: String,
    pub symbol: Option<String>,
    /// "Keyboard", "Keypad", "Consumer", "Consumer AL", ...
    pub context: String,
}

impl Keycode {
    /// The shortest alias (the first one among equally short aliases). This is
    /// the form hand-written ZMK keymaps usually use: `RET`, `BSPC`, `N1`.
    pub fn short_name(&self) -> &str {
        self.names
            .iter()
            .min_by_key(|n| n.len())
            .map(String::as_str)
            .unwrap_or("")
    }
}

/// A search result. `name` is the alias that matched best (for matches on the
/// description or symbol, and for the empty query, the shortest alias).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub index: usize,
    pub score: i32,
    pub name: String,
}

#[derive(Deserialize)]
struct RawKeycode {
    names: Vec<String>,
    description: String,
    #[serde(default)]
    symbol: Option<String>,
    context: String,
    #[serde(default)]
    os: HashMap<String, Option<bool>>,
}

/// The keycode catalogue.
pub struct KeycodeCatalog {
    codes: Vec<Keycode>,
    /// Uppercased alias -> index.
    by_name: HashMap<String, usize>,
    /// Per entry: lowercased description tokens, whole (whitespace separated)
    /// and alphanumeric runs.
    desc_tokens: Vec<Vec<String>>,
    /// Per entry: the lowercased first whitespace token of the description
    /// (the key's own character for punctuation: "!" for EXCL, "1" for N1).
    desc_first: Vec<String>,
    /// Per entry: a small penalty for limited OS support, used as a tie-break.
    os_penalty: Vec<i32>,
}

// Score tiers. Each tier is 1000 wide and the within-tier adjustments never
// exceed 1000, so a better tier always wins regardless of name length.
const TIER_EXACT: i32 = 6000;
const TIER_SYMBOL: i32 = 5000;
const TIER_PREFIX: i32 = 4000;
const TIER_SUBSTRING: i32 = 3000;
const TIER_DESCRIPTION: i32 = 2000;
const TIER_FUZZY: i32 = 1000;
/// Per character of the returned name: shorter names win within a tier.
const LENGTH_WEIGHT: i32 = 20;
const MAX_COUNTED_LENGTH: i32 = 40;
/// Substring match at the start of an `_`-separated segment (`C_VOL_UP` for
/// "vol"). Smaller than one character of length: a tie-break only.
const SEGMENT_BONUS: i32 = 10;
/// All query words equal description words (not just prefixes).
const DESCRIPTION_EXACT_BONUS: i32 = 50;
/// The description starts with the query ("1 and !" for "1"): beats `F1`.
const DESCRIPTION_FIRST_BONUS: i32 = 5;
/// In the description tier, the description starting with the whole query is
/// a strong signal that the key *is* that character: "!" -> EXCL, not N1
/// ("1 and ! [Exclamation]").
const DESCRIPTION_LEADS_BONUS: i32 = 150;
/// Fuzzy matches: per skipped character, capped.
const FUZZY_GAP_WEIGHT: i32 = 5;
const FUZZY_GAP_CAP: i32 = 150;

impl KeycodeCatalog {
    /// Loads data/zmk-keycodes.json via include_str!.
    pub fn bundled() -> KeycodeCatalog {
        KeycodeCatalog::from_json(KEYCODES_JSON).expect("bundled zmk-keycodes.json is valid")
    }

    /// Parses a catalogue in the format of `data/zmk-keycodes.json`.
    pub fn from_json(json: &str) -> Result<KeycodeCatalog, serde_json::Error> {
        let raw: Vec<RawKeycode> = serde_json::from_str(json)?;
        let mut codes = Vec::with_capacity(raw.len());
        let mut by_name = HashMap::new();
        let mut desc_tokens = Vec::with_capacity(raw.len());
        let mut desc_first = Vec::with_capacity(raw.len());
        let mut os_penalty = Vec::with_capacity(raw.len());

        for (index, r) in raw.into_iter().enumerate() {
            let names: Vec<String> = r.names.into_iter().filter(|n| !n.contains('(')).collect();
            for n in &names {
                by_name.entry(n.to_ascii_uppercase()).or_insert(index);
            }

            let lower = r.description.to_lowercase();
            let mut tokens = Vec::new();
            for word in lower.split_whitespace() {
                tokens.push(word.to_string());
                for run in word.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()) {
                    if run != word {
                        tokens.push(run.to_string());
                    }
                }
            }
            desc_first.push(lower.split_whitespace().next().unwrap_or("").to_string());
            desc_tokens.push(tokens);

            let penalty: i32 = r
                .os
                .values()
                .map(|v| match v {
                    Some(true) => 0,
                    None => 1,
                    Some(false) => 2,
                })
                .sum();
            os_penalty.push(penalty.min(9));

            codes.push(Keycode {
                names,
                description: r.description,
                symbol: r.symbol,
                context: r.context,
            });
        }

        Ok(KeycodeCatalog {
            codes,
            by_name,
            desc_tokens,
            desc_first,
            os_penalty,
        })
    }

    pub fn all(&self) -> &[Keycode] {
        &self.codes
    }

    /// Panics if `index` is out of range, like slice indexing.
    pub fn get(&self, index: usize) -> &Keycode {
        &self.codes[index]
    }

    /// By any alias, case-insensitive.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(&name.trim().to_ascii_uppercase()).copied()
    }

    /// Ranked: exact alias match > symbol match > alias prefix > alias
    /// substring > description word match > fuzzy subsequence. Shorter names
    /// win ties, then entries with wider OS support, then file order.
    /// Case-insensitive (ASCII case folding, like `find`); spaces in the
    /// query match `_` in names ("volume up"). A query of punctuation is
    /// matched against aliases like any other, so "_" lists the aliases that
    /// contain an underscore before UNDER, whose only match is its
    /// description. Empty query = all, in file order. At most `limit` hits.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let query = query.trim();
        if query.is_empty() {
            return self
                .codes
                .iter()
                .enumerate()
                .take(limit)
                .map(|(index, k)| SearchHit {
                    index,
                    score: 0,
                    name: k.short_name().to_string(),
                })
                .collect();
        }

        let q_name = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("_")
            .to_ascii_uppercase();
        let q_lower = query.to_lowercase();
        let q_words: Vec<&str> = q_lower.split_whitespace().collect();
        let q_fuzzy: Vec<char> = q_name.chars().filter(|&c| c != '_').collect();

        let mut hits: Vec<SearchHit> = Vec::new();
        for (index, code) in self.codes.iter().enumerate() {
            let leads = self.desc_first[index] == q_lower;
            let mut tiebreak = -self.os_penalty[index];
            if leads {
                tiebreak += DESCRIPTION_FIRST_BONUS;
            }
            let length_cost = |name: &str| LENGTH_WEIGHT * (name.len() as i32).min(MAX_COUNTED_LENGTH);

            let mut best: Option<(i32, &str)> = None;
            for alias in &code.names {
                let alias_up = alias.to_ascii_uppercase();
                let base = if alias_up == q_name {
                    Some(TIER_EXACT)
                } else if alias_up.starts_with(&q_name) {
                    Some(TIER_PREFIX)
                } else if let Some(pos) = find_substring(&alias_up, &q_name) {
                    let at_segment = alias_up.as_bytes()[pos - 1] == b'_';
                    Some(TIER_SUBSTRING + if at_segment { SEGMENT_BONUS } else { 0 })
                } else {
                    fuzzy_gaps(&alias_up, &q_fuzzy)
                        .map(|gaps| TIER_FUZZY - (gaps * FUZZY_GAP_WEIGHT).min(FUZZY_GAP_CAP))
                };
                if let Some(base) = base {
                    consider(base - length_cost(alias) + tiebreak, alias, &mut best);
                }
            }

            let short = code.short_name();
            if code.symbol.as_deref().is_some_and(|s| s.to_lowercase() == q_lower) {
                consider(TIER_SYMBOL - length_cost(short) + tiebreak, short, &mut best);
            }

            if let Some(all_exact) = self.description_match(index, &q_words) {
                let mut bonus = if all_exact { DESCRIPTION_EXACT_BONUS } else { 0 };
                if leads {
                    bonus += DESCRIPTION_LEADS_BONUS;
                }
                consider(
                    TIER_DESCRIPTION + bonus - length_cost(short) + tiebreak,
                    short,
                    &mut best,
                );
            }

            if let Some((score, name)) = best {
                hits.push(SearchHit {
                    index,
                    score,
                    name: name.to_string(),
                });
            }
        }

        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then(a.name.len().cmp(&b.name.len()))
                .then(a.index.cmp(&b.index))
        });
        hits.truncate(limit);
        hits
    }

    /// Some(all_exact) when every query word matches a description token:
    /// equal to a token, or (for alphanumeric words) a prefix of one.
    fn description_match(&self, index: usize, q_words: &[&str]) -> Option<bool> {
        if q_words.is_empty() {
            return None;
        }
        let tokens = &self.desc_tokens[index];
        let mut all_exact = true;
        for qw in q_words {
            if tokens.iter().any(|t| t == qw) {
                continue;
            }
            let alnum = qw.chars().all(char::is_alphanumeric);
            if alnum && tokens.iter().any(|t| t.starts_with(qw)) {
                all_exact = false;
                continue;
            }
            return None;
        }
        Some(all_exact)
    }
}

/// Keep the better of two candidate matches for one entry: higher score,
/// then the shorter name.
fn consider<'a>(score: i32, name: &'a str, best: &mut Option<(i32, &'a str)>) {
    if best.is_none_or(|(s, n)| score > s || (score == s && name.len() < n.len())) {
        *best = Some((score, name));
    }
}

/// Byte offset of `needle` in `hay` (both ASCII uppercase), skipping offset 0
/// (that is a prefix match, handled separately).
fn find_substring(hay: &str, needle: &str) -> Option<usize> {
    hay.get(1..)?.find(needle).map(|p| p + 1)
}

/// If `query` is a subsequence of `name`, the number of skipped characters
/// between the first and last matched character (greedy, left to right).
fn fuzzy_gaps(name: &str, query: &[char]) -> Option<i32> {
    if query.len() < 2 {
        return None; // a single character is covered by the substring tier
    }
    let mut chars = name.chars().enumerate();
    let mut first = None;
    let mut last = 0;
    for &qc in query {
        let (i, _) = chars.by_ref().find(|&(_, c)| c == qc)?;
        first.get_or_insert(i);
        last = i;
    }
    let first = first?;
    Some((last - first + 1 - query.len()) as i32)
}

/// Modifier state of a keystroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub gui: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Gui,
}

/// Named (multi-character) keys as GPUI's Linux backend reports them, see
/// `keystroke_to_zmk` for the source.
const NAMED_KEYS: &[(&str, &str)] = &[
    // Explicit arms of `keystroke_from_xkb`.
    ("enter", "RET"),
    ("pageup", "PG_UP"),
    ("pagedown", "PG_DN"),
    ("tab", "TAB"),
    ("space", "SPACE"),
    ("backspace", "BSPC"),
    ("delete", "DEL"),
    ("escape", "ESC"),
    ("left", "LEFT"),
    ("right", "RIGHT"),
    ("up", "UP"),
    ("down", "DOWN"),
    ("home", "HOME"),
    ("end", "END"),
    ("insert", "INS"),
    ("back", "C_AC_BACK"),
    ("forward", "C_AC_FORWARD"),
    ("cut", "C_AC_CUT"),
    ("copy", "C_AC_COPY"),
    ("paste", "C_AC_PASTE"),
    ("new", "C_AC_NEW"),
    ("open", "C_AC_OPEN"),
    ("save", "C_AC_SAVE"),
    // Fallback arm: the lowercased xkb keysym name. Caps_Lock and Num_Lock are
    // modifier keysyms GPUI never sends as key-downs; mapped for callers that
    // synthesise them.
    ("caps_lock", "CAPS"),
    ("print", "PSCRN"),
    ("sys_req", "SYSREQ"),
    ("scroll_lock", "SLCK"),
    ("pause", "PAUSE_BREAK"),
    ("break", "PAUSE_BREAK"),
    ("menu", "K_APP"),
    ("num_lock", "KP_NUM"),
    ("undo", "C_AC_UNDO"),
    ("redo", "C_AC_REDO"),
    ("find", "C_AC_FIND"),
    ("help", "K_HELP"),
    ("cancel", "K_CANCEL"),
    ("execute", "K_EXEC"),
    ("select", "K_SELECT"),
    ("clear", "CLEAR"),
    ("xf86audioraisevolume", "C_VOL_UP"),
    ("xf86audiolowervolume", "C_VOL_DN"),
    ("xf86audiomute", "C_MUTE"),
    ("xf86audioplay", "C_PP"),
    ("xf86audiopause", "C_PAUSE"),
    ("xf86audiostop", "C_STOP"),
    ("xf86audionext", "C_NEXT"),
    ("xf86audioprev", "C_PREV"),
    ("xf86audiorecord", "C_REC"),
    ("xf86audiorewind", "C_RW"),
    ("xf86audioforward", "C_FF"),
    ("xf86eject", "C_EJECT"),
    ("xf86monbrightnessup", "C_BRI_UP"),
    ("xf86monbrightnessdown", "C_BRI_DN"),
    ("xf86calculator", "C_AL_CALC"),
    ("xf86mail", "C_AL_MAIL"),
    ("xf86www", "C_AL_WWW"),
    ("xf86mycomputer", "C_AL_MY_COMPUTER"),
    ("xf86explorer", "C_AL_FILES"),
    ("xf86homepage", "C_AC_HOME"),
    ("xf86search", "C_AC_SEARCH"),
    ("xf86reload", "C_AC_REFRESH"),
    ("xf86refresh", "C_AC_REFRESH"),
    ("xf86favorites", "C_AC_BOOKMARKS"),
    ("xf86sleep", "C_SLEEP"),
    ("xf86poweroff", "C_PWR"),
    ("xf86screensaver", "C_AL_LOCK"),
    // F13..F23 under the stock xkb keymap. A ZMK F13..F24 arrives as evdev
    // KEY_F13..KEY_F24 (xkb <FK13>..<FK24>), but xkeyboard-config's
    // `symbols/inet` (included by every `evdev` layout, Ubuntu's default)
    // binds those keycodes to XF86 keysyms rather than F13..F24, so GPUI's
    // fallback reports the lowercased keysym name. Verified on Ubuntu with
    // `xkbcomp -xkb :0 -` (rules evdev, pc105, us):
    //   <FK13> XF86Tools          <FK14>..<FK18> XF86Launch5..XF86Launch9
    //   <FK20> XF86AudioMicMute   <FK21> XF86TouchpadToggle
    //   <FK22> XF86TouchpadOn     <FK23> XF86TouchpadOff, level 2 (Shift or
    //                             Super held) XF86Assistant
    //   <FK19> and <FK24> are NoSymbol: indistinguishable, so unmapped.
    // A keymap that does bind F13..F24 reports "f13".."f24" (handled in
    // `base_key`). Two of these keysyms have a second source in the same
    // keymap: XF86Tools is also <I179> (KEY_CONFIG, i.e. C_AL_CCC) and
    // XF86TouchpadToggle is also <ZEHA> (KEY_ZENKAKUHANKAKU, i.e. LANG5).
    // GPUI's `Keystroke` carries no keycode, so the F-key wins: it is what a
    // ZMK user pressing these keys almost always has bound. XF86AudioMicMute
    // and XF86Touchpad* have no ZMK keycode of their own, so F20..F23 is
    // the only meaningful answer for them. XF86Assistant arrives with the
    // Shift/Super flags that selected it (the Copilot key is Shift+Super+F23
    // and comes out as LS(LG(F23))).
    ("xf86tools", "F13"),
    ("xf86launch5", "F14"),
    ("xf86launch6", "F15"),
    ("xf86launch7", "F16"),
    ("xf86launch8", "F17"),
    ("xf86launch9", "F18"),
    ("xf86audiomicmute", "F20"),
    ("xf86touchpadtoggle", "F21"),
    ("xf86touchpadon", "F22"),
    ("xf86touchpadoff", "F23"),
    ("xf86assistant", "F23"),
    // Japanese and Korean keys: the ZMK INTn/LANGn usages arrive as the
    // evdev keys below, which the `evdev` layouts bind to these keysyms
    // (keycodes 98..131 are outside GPUI's `guess_ascii` table, so the
    // lowercased keysym name is reported). HID usage -> evdev -> keysym:
    //   INT2 0x88 KEY_KATAKANAHIRAGANA <HKTG> Hiragana_Katakana
    //   INT3 0x89 KEY_YEN              <AE13> yen (jp(OADG109A); plain
    //                                  jp has backslash there: "\\" -> BSLH)
    //   INT4 0x8A KEY_HENKAN           <HENK> Henkan_Mode
    //   INT5 0x8B KEY_MUHENKAN         <MUHE> Muhenkan
    //   LANG1 0x90 KEY_HANGEUL         <HNGL> Hangul
    //   LANG2 0x91 KEY_HANJA           <HJCV> Hangul_Hanja
    //   LANG3 0x92 KEY_KATAKANA        <KATA> Katakana
    //   LANG4 0x93 KEY_HIRAGANA        <HIRA> Hiragana
    //   LANG5 0x94 KEY_ZENKAKUHANKAKU  <ZEHA>, which the stock keymap binds
    //                                  to XF86TouchpadToggle (-> F21, above);
    //                                  "zenkaku_hankaku" is for keymaps that
    //                                  bind the keysym there instead.
    // INT1 (Ro, <AB11>) is backslash/underscore on jp ("\\" -> BSLH); INT6
    // (<JPCM>) and INT1/INT3 have no symbol on the us layout (NoSymbol).
    ("hiragana_katakana", "INT2"),
    ("yen", "INT3"),
    ("henkan_mode", "INT4"),
    ("muhenkan", "INT5"),
    ("hangul", "LANG1"),
    ("hangul_hanja", "LANG2"),
    ("katakana", "LANG3"),
    ("hiragana", "LANG4"),
    ("zenkaku_hankaku", "LANG5"),
    // Keypad keys: GPUI strips the "kp_" prefix, so KP_Enter is "enter" and
    // KP_1 is "1" (indistinguishable from the main keys, which win). These
    // are the keypad-only names that survive.
    ("add", "KP_PLUS"),
    ("subtract", "KP_MINUS"),
    ("multiply", "KP_MULTIPLY"),
    ("divide", "KP_DIVIDE"),
    ("decimal", "KP_DOT"),
    ("separator", "KP_COMMA"),
    ("equal", "KP_EQUAL"),
];

/// Unshifted US punctuation.
const PUNCTUATION: &[(&str, &str)] = &[
    ("-", "MINUS"),
    ("=", "EQUAL"),
    ("[", "LBKT"),
    ("]", "RBKT"),
    ("\\", "BSLH"),
    (";", "SEMI"),
    ("'", "SQT"),
    ("`", "GRAVE"),
    (",", "COMMA"),
    (".", "DOT"),
    ("/", "FSLH"),
    (" ", "SPACE"),
];

/// Shifted US symbols. GPUI reports these as the symbol itself with the shift
/// flag cleared; the ZMK keycodes already include the shift, so a shift flag
/// that does arrive with them is ignored.
const SHIFTED_SYMBOLS: &[(&str, &str)] = &[
    ("!", "EXCL"),
    ("@", "AT"),
    ("#", "HASH"),
    ("$", "DLLR"),
    ("%", "PRCNT"),
    ("^", "CARET"),
    ("&", "AMPS"),
    ("*", "ASTRK"),
    ("(", "LPAR"),
    (")", "RPAR"),
    ("_", "UNDER"),
    ("+", "PLUS"),
    ("{", "LBRC"),
    ("}", "RBRC"),
    ("|", "PIPE"),
    (":", "COLON"),
    ("\"", "DQT"),
    ("~", "TILDE"),
    ("<", "LT"),
    (">", "GT"),
    ("?", "QMARK"),
];

/// Lone modifier keys: GPUI's names ("shift", "control", "alt", "platform",
/// as `Keystroke::is_modifier_key` lists them), common spellings, and the
/// lowercased xkb keysym names with their side.
const MODIFIER_KEYS: &[(&str, &str, Modifier)] = &[
    ("shift", "LSHFT", Modifier::Shift),
    ("shift_l", "LSHFT", Modifier::Shift),
    ("shift_r", "RSHFT", Modifier::Shift),
    ("control", "LCTRL", Modifier::Ctrl),
    ("ctrl", "LCTRL", Modifier::Ctrl),
    ("control_l", "LCTRL", Modifier::Ctrl),
    ("control_r", "RCTRL", Modifier::Ctrl),
    ("alt", "LALT", Modifier::Alt),
    ("alt_l", "LALT", Modifier::Alt),
    ("meta_l", "LALT", Modifier::Alt),
    ("alt_r", "RALT", Modifier::Alt),
    ("meta_r", "RALT", Modifier::Alt),
    ("iso_level3_shift", "RALT", Modifier::Alt),
    ("super", "LGUI", Modifier::Gui),
    ("platform", "LGUI", Modifier::Gui),
    ("cmd", "LGUI", Modifier::Gui),
    ("win", "LGUI", Modifier::Gui),
    ("super_l", "LGUI", Modifier::Gui),
    ("super_r", "RGUI", Modifier::Gui),
];

enum BaseKey {
    Plain(String),
    /// Already includes shift (EXCL, LPAR, ...): an explicit shift is dropped.
    ShiftedSymbol(&'static str),
    Modifier(&'static str, Modifier),
}

fn base_key(key: &str) -> Option<BaseKey> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(BaseKey::Plain(c.to_ascii_uppercase().to_string()));
        }
        if c.is_ascii_digit() {
            return Some(BaseKey::Plain(format!("N{c}")));
        }
        if let Some(&(_, zmk)) = SHIFTED_SYMBOLS.iter().find(|(k, _)| *k == key) {
            return Some(BaseKey::ShiftedSymbol(zmk));
        }
        if let Some(&(_, zmk)) = PUNCTUATION.iter().find(|(k, _)| *k == key) {
            return Some(BaseKey::Plain(zmk.to_string()));
        }
        return None;
    }

    let lower = key.to_ascii_lowercase();
    // "f1".."f24" exactly: plain ASCII digits without a leading zero (so
    // `parse` never sees a sign: "f+5" is not a function key).
    if let Some(digits) = lower.strip_prefix('f')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !digits.starts_with('0')
        && let Ok(n) = digits.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(BaseKey::Plain(format!("F{n}")));
    }
    if let Some(&(_, zmk, m)) = MODIFIER_KEYS.iter().find(|(k, _, _)| *k == lower) {
        return Some(BaseKey::Modifier(zmk, m));
    }
    NAMED_KEYS
        .iter()
        .find(|(k, _)| *k == lower)
        .map(|&(_, zmk)| BaseKey::Plain(zmk.to_string()))
}

/// Map a keystroke as GPUI reports it (key name + modifiers) to a ZMK &kp parameter.
/// key "t" + ctrl+shift -> "LC(LS(T))"; "enter" -> "RET"; "1" + shift -> "LS(N1)";
/// "!" (if GPUI reports the shifted symbol) -> "EXCL"; "f5" -> "F5"; "space" -> "SPACE".
/// Modifier order when wrapping, outermost first: LC, LS, LA, LG.
/// A lone modifier key ("shift", "control", "alt", "super"/"platform") -> "LSHFT"/"LCTRL"/"LALT"/"LGUI".
/// Returns None for keys with no ZMK equivalent. Every name returned must exist in the catalogue.
///
/// Source of the key names: `keystroke_from_xkb` in
/// `crates/gpui_linux/src/linux/platform.rs` of zed-industries/zed (read at
/// main 48293a78; identical in the gpui-fast-linux 0.1.20 that gpui-kit 0.12
/// uses). On Linux (X11 and Wayland) GPUI reports:
///
/// | GPUI `key`                                   | ZMK                     |
/// | -------------------------------------------- | ----------------------- |
/// | "a".."z" (always lowercase; shift kept)      | A..Z, shift -> LS(A)    |
/// | "0".."9"                                     | N0..N9                  |
/// | "f1".."f24" (lowercased keysym name)         | F1..F24                 |
/// | stock Ubuntu keymap: "xf86tools" "xf86launch5".."xf86launch9" | F13 F14..F18 |
/// | "xf86audiomicmute" "xf86touchpadtoggle" "xf86touchpadon" "xf86touchpadoff" | F20 F21 F22 F23 |
/// | "hiragana_katakana" "yen" "henkan_mode" "muhenkan" | INT2 INT3 INT4 INT5 |
/// | "hangul" "hangul_hanja" "katakana" "hiragana" "zenkaku_hankaku" | LANG1..LANG5 |
/// | "enter" (Return and KP_Enter)                | RET                     |
/// | "escape" "tab" (also Shift+Tab) "backspace"  | ESC TAB BSPC            |
/// | "space" "delete" "insert"                    | SPACE DEL INS           |
/// | "left" "right" "up" "down"                   | LEFT RIGHT UP DOWN      |
/// | "home" "end" "pageup" "pagedown"             | HOME END PG_UP PG_DN    |
/// | "-" "=" "[" "]" "\\" ";" "'" "`" "," "." "/" | MINUS EQUAL LBKT RBKT BSLH SEMI SQT GRAVE COMMA DOT FSLH |
/// | "!" "@" "#" "$" "%" "^" "&" "*" "(" ")"      | EXCL AT HASH DLLR PRCNT CARET AMPS ASTRK LPAR RPAR |
/// | "_" "+" "{" "}" "\|" ":" "\"" "~" "<" ">" "?"| UNDER PLUS LBRC RBRC PIPE COLON DQT TILDE LT GT QMARK |
/// | "back" "forward" "cut" "copy" "paste" "new" "open" "save" | C_AC_* |
/// | "print" "scroll_lock" "pause" "menu"        | PSCRN SLCK PAUSE_BREAK K_APP |
/// | "help" "undo" "redo" "find" "cancel"         | K_HELP C_AC_UNDO C_AC_REDO C_AC_FIND K_CANCEL |
/// | "execute" "select" "clear"                   | K_EXEC K_SELECT CLEAR   |
/// | "xf86audioraisevolume" etc. (media keys)     | C_VOL_UP, C_MUTE, C_PP, ... |
/// | keypad: "kp_" is stripped: "add" "subtract" "multiply" "divide" "decimal" | KP_PLUS KP_MINUS KP_MULTIPLY KP_DIVIDE KP_DOT |
///
/// Shifted symbols arrive as the symbol itself and GPUI clears `shift` for
/// any single-character key without case, so Shift+1 is "!" with no shift on
/// a US layout; "1" + shift is still accepted and gives `LS(N1)`. Shift
/// together with a shifted symbol is dropped (`EXCL`, not `LS(EXCL)`). Shift
/// + letter keeps the shift explicitly: `LS(T)`.
///
/// Lone modifiers: GPUI's Linux clients (X11 and Wayland) never send a
/// key-down for modifier keysyms (`keysym.is_modifier_key()` from xkeysym:
/// `Shift_L..=Hyper_R`, which includes Caps_Lock, plus the ISO lock/shift keys,
/// Mode_switch and Num_Lock; they only surface as `ModifiersChanged`). So a
/// caller that wants to assign a lone modifier, Caps Lock or Num Lock has to
/// synthesise the key name ("shift", "control", "alt", "super"/"platform", the
/// xkb names "shift_r", "control_r", "alt_r", "super_r" for the right side,
/// "caps_lock" -> CAPS, "num_lock" -> KP_NUM). The key's own modifier flag is ignored: "shift" + shift -> "LSHFT",
/// "shift" + ctrl -> "LC(LSHFT)".
pub fn keystroke_to_zmk(key: &str, mods: Mods) -> Option<String> {
    let mut mods = mods;
    let base = match base_key(key)? {
        BaseKey::Plain(name) => name,
        BaseKey::ShiftedSymbol(name) => {
            mods.shift = false;
            name.to_string()
        }
        BaseKey::Modifier(name, m) => {
            match m {
                Modifier::Ctrl => mods.ctrl = false,
                Modifier::Shift => mods.shift = false,
                Modifier::Alt => mods.alt = false,
                Modifier::Gui => mods.gui = false,
            }
            name.to_string()
        }
    };
    Some(wrap_mods(base, mods))
}

/// Wrap `code` in modifier functions, outermost first LC, LS, LA, LG.
pub fn wrap_mods(code: String, mods: Mods) -> String {
    let mut out = code;
    if mods.gui {
        out = format!("LG({out})");
    }
    if mods.alt {
        out = format!("LA({out})");
    }
    if mods.shift {
        out = format!("LS({out})");
    }
    if mods.ctrl {
        out = format!("LC({out})");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> KeycodeCatalog {
        KeycodeCatalog::bundled()
    }

    fn top(c: &KeycodeCatalog, q: &str) -> SearchHit {
        c.search(q, 10).into_iter().next().unwrap_or_else(|| panic!("no hit for {q:?}"))
    }

    fn top_names(c: &KeycodeCatalog, q: &str, n: usize) -> Vec<String> {
        c.search(q, n).into_iter().map(|h| h.name).collect()
    }

    const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
        gui: false,
    };
    const SHIFT: Mods = Mods {
        shift: true,
        ..NONE
    };

    #[test]
    fn loads_bundled() {
        let c = cat();
        assert_eq!(c.all().len(), 366);
        assert_eq!(c.get(0).names, vec!["A"]);
        assert_eq!(c.get(0).context, "Keyboard");
        let ret = c.find("RET").unwrap();
        assert_eq!(c.get(ret).names, vec!["RETURN", "ENTER", "RET"]);
        assert_eq!(c.get(ret).short_name(), "RET");
        assert!(c.get(ret).symbol.is_some());
    }

    #[test]
    fn pseudo_aliases_dropped() {
        let c = cat();
        for k in c.all() {
            assert!(!k.names.is_empty());
            assert!(k.names.iter().all(|n| !n.contains('(')), "{:?}", k.names);
        }
        let lgui = c.find("LGUI").unwrap();
        assert_eq!(c.get(lgui).names[0], "LEFT_GUI");
        assert!(c.find("LC(code)").is_none());
        for h in c.search("lc", 50).into_iter().chain(c.search("code", 50)) {
            assert!(!h.name.contains('('));
        }
    }

    #[test]
    fn find_is_case_insensitive() {
        let c = cat();
        assert_eq!(c.find("ret"), c.find("RETURN"));
        assert_eq!(c.find("Enter"), c.find("RET"));
        assert_eq!(c.find("lshft"), c.find("LEFT_SHIFT"));
        assert_eq!(c.find("n1"), c.find("NUMBER_1"));
        assert!(c.find("NOT_A_KEY").is_none());
        assert!(c.find("").is_none());
    }

    #[test]
    fn rank_common_queries() {
        let c = cat();
        let ret = c.find("RET").unwrap();
        let h = top(&c, "ent");
        assert_eq!((h.index, h.name.as_str()), (ret, "ENTER"));
        let h = top(&c, "ret");
        assert_eq!((h.index, h.name.as_str()), (ret, "RET"));
        let h = top(&c, "return");
        assert_eq!((h.index, h.name.as_str()), (ret, "RETURN"));
        assert_eq!(top(&c, "w").name, "W");
        assert_eq!(top(&c, "W").name, "W");
        assert_eq!(top(&c, "a").name, "A");
        let h = top(&c, "spa");
        assert_eq!((h.index, h.name.as_str()), (c.find("SPACE").unwrap(), "SPACE"));
        let lshift = c.find("LEFT_SHIFT").unwrap();
        let h = top(&c, "lshift");
        assert_eq!((h.index, h.name.as_str()), (lshift, "LSHIFT"));
        let h = top(&c, "lshft");
        assert_eq!((h.index, h.name.as_str()), (lshift, "LSHFT"));
        let h = top(&c, "LShift");
        assert_eq!(h.index, lshift);
        let h = top(&c, "esc");
        assert_eq!((h.index, h.name.as_str()), (c.find("ESCAPE").unwrap(), "ESC"));
        assert_eq!(top(&c, "escape").name, "ESCAPE");
    }

    #[test]
    fn rank_digits() {
        let c = cat();
        let h = top(&c, "1");
        assert_eq!((h.index, h.name.as_str()), (c.find("NUMBER_1").unwrap(), "N1"));
        for d in 0..=9 {
            let h = top(&c, &d.to_string());
            assert_eq!(h.name, format!("N{d}"), "query {d}");
        }
        assert_eq!(top(&c, "n1").name, "N1");
        assert_eq!(top(&c, "number_1").name, "NUMBER_1");
    }

    #[test]
    fn rank_volume() {
        let c = cat();
        let hits = c.search("vol", 10);
        assert!(hits.len() >= 4);
        let mut seen = std::collections::HashSet::new();
        for h in &hits[..4] {
            assert!(seen.insert(h.index), "duplicate entry in {hits:?}");
            assert!(c.get(h.index).description.starts_with("Volume"), "{hits:?}");
        }
        // Consumer volume keys (work on macOS too) beat the keyboard-page ones.
        assert_eq!(hits[0].name, "C_VOL_UP");
        assert_eq!(hits[1].name, "C_VOL_DN");
        let names = top_names(&c, "volume up", 3);
        assert!(names[0].contains("VOLUME_UP"), "{names:?}");
    }

    #[test]
    fn rank_tiers_and_ties() {
        let c = cat();
        // Exact beats prefix: "up" is UP_ARROW, not C_MENU_UP / UNDERSCORE.
        assert_eq!(top(&c, "up").name, "UP");
        // Prefix beats substring, shorter prefix wins.
        assert_eq!(top(&c, "pg").name, "PG_UP");
        assert_eq!(top(&c, "bsp").name, "BSPC");
        assert_eq!(top(&c, "del").name, "DEL");
        assert_eq!(top(&c, "ctrl").name, "LCTRL");
        assert_eq!(top(&c, "gui").name, "LGUI");
        // Symbol and description matches return the short alias.
        assert_eq!(top(&c, "!").name, "EXCL");
        assert_eq!(top(&c, "(").name, "LPAR");
        assert_eq!(top(&c, "?").name, "QMARK");
        assert_eq!(top(&c, "⮐").name, "RET");
        assert_eq!(top(&c, "exclamation").name, "EXCLAMATION");
        assert!(c.get(top(&c, "brightness").index).description.contains("Brightness"));
        // Description-only match: no alias contains "internet".
        let h = top(&c, "internet");
        assert!(["K_WWW", "C_AL_WWW"].contains(&h.name.as_str()), "{h:?}");
        assert!(h.score > TIER_FUZZY && h.score < TIER_SUBSTRING, "{h:?}");
        let h = top(&c, "calculator");
        assert!(c.get(h.index).description == "Calculator");
        // Punctuation queries: no alias contains "-" or "=", so the key whose
        // description starts with the character wins.
        assert_eq!(top(&c, "-").name, "MINUS");
        assert_eq!(top(&c, "=").name, "EQUAL");
        // Fuzzy subsequence finds something sensible and ranks below real matches.
        let h = top(&c, "pgdn");
        assert_eq!(h.name, "PG_DN");
        assert!(h.score < TIER_DESCRIPTION);
        // Scores are non-increasing.
        let hits = c.search("c", 100);
        assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
        assert_eq!(hits[0].name, "C");
    }

    #[test]
    fn empty_query_lists_all_in_file_order() {
        let c = cat();
        let hits = c.search("", 1000);
        assert_eq!(hits.len(), 366);
        assert!(hits.iter().enumerate().all(|(i, h)| h.index == i));
        assert_eq!(c.search("   ", 5).len(), 5);
        assert_eq!(c.search("", 3).iter().map(|h| h.index).collect::<Vec<_>>(), vec![0, 1, 2]);
        assert!(c.search("a", 0).is_empty());
        assert!(c.search("zzzzqqq", 10).is_empty());
    }

    #[test]
    fn one_hit_per_entry() {
        let c = cat();
        for q in ["a", "e", "ret", "vol", "left", "shift", "1", "c_"] {
            let hits = c.search(q, 1000);
            let mut seen = std::collections::HashSet::new();
            assert!(hits.iter().all(|h| seen.insert(h.index)), "duplicates for {q}");
        }
    }

    #[test]
    fn keystrokes_from_spec() {
        let ctrl_shift = Mods {
            ctrl: true,
            shift: true,
            ..NONE
        };
        assert_eq!(keystroke_to_zmk("t", ctrl_shift).as_deref(), Some("LC(LS(T))"));
        assert_eq!(keystroke_to_zmk("enter", NONE).as_deref(), Some("RET"));
        assert_eq!(keystroke_to_zmk("1", SHIFT).as_deref(), Some("LS(N1)"));
        assert_eq!(keystroke_to_zmk("!", NONE).as_deref(), Some("EXCL"));
        assert_eq!(keystroke_to_zmk("f5", NONE).as_deref(), Some("F5"));
        assert_eq!(keystroke_to_zmk("space", NONE).as_deref(), Some("SPACE"));
        assert_eq!(keystroke_to_zmk("shift", NONE).as_deref(), Some("LSHFT"));
        assert_eq!(keystroke_to_zmk("control", NONE).as_deref(), Some("LCTRL"));
        assert_eq!(keystroke_to_zmk("alt", NONE).as_deref(), Some("LALT"));
        assert_eq!(keystroke_to_zmk("super", NONE).as_deref(), Some("LGUI"));
        assert_eq!(keystroke_to_zmk("platform", NONE).as_deref(), Some("LGUI"));
    }

    #[test]
    fn keystroke_modifiers() {
        let all = Mods {
            ctrl: true,
            shift: true,
            alt: true,
            gui: true,
        };
        assert_eq!(keystroke_to_zmk("x", all).as_deref(), Some("LC(LS(LA(LG(X))))"));
        assert_eq!(keystroke_to_zmk("x", Mods { alt: true, gui: true, ..NONE }).as_deref(), Some("LA(LG(X))"));
        assert_eq!(keystroke_to_zmk("x", Mods { ctrl: true, gui: true, ..NONE }).as_deref(), Some("LC(LG(X))"));
        assert_eq!(keystroke_to_zmk("t", SHIFT).as_deref(), Some("LS(T)"));
        assert_eq!(keystroke_to_zmk("T", NONE).as_deref(), Some("T"));
        assert_eq!(keystroke_to_zmk("tab", SHIFT).as_deref(), Some("LS(TAB)"));
        // Shifted symbols swallow an explicit shift but keep other modifiers.
        assert_eq!(keystroke_to_zmk("!", SHIFT).as_deref(), Some("EXCL"));
        assert_eq!(keystroke_to_zmk("?", Mods { ctrl: true, shift: true, ..NONE }).as_deref(), Some("LC(QMARK)"));
        // A lone modifier ignores its own flag.
        assert_eq!(keystroke_to_zmk("shift", SHIFT).as_deref(), Some("LSHFT"));
        assert_eq!(keystroke_to_zmk("shift", Mods { ctrl: true, shift: true, ..NONE }).as_deref(), Some("LC(LSHFT)"));
        assert_eq!(keystroke_to_zmk("control_r", Mods { ctrl: true, ..NONE }).as_deref(), Some("RCTRL"));
        assert_eq!(keystroke_to_zmk("super_r", NONE).as_deref(), Some("RGUI"));
        assert_eq!(keystroke_to_zmk("iso_level3_shift", NONE).as_deref(), Some("RALT"));
    }

    #[test]
    fn keystroke_named_keys() {
        let cases = [
            ("escape", "ESC"),
            ("backspace", "BSPC"),
            ("tab", "TAB"),
            ("delete", "DEL"),
            ("insert", "INS"),
            ("home", "HOME"),
            ("end", "END"),
            ("pageup", "PG_UP"),
            ("pagedown", "PG_DN"),
            ("left", "LEFT"),
            ("right", "RIGHT"),
            ("up", "UP"),
            ("down", "DOWN"),
            ("f1", "F1"),
            ("f12", "F12"),
            ("f24", "F24"),
            ("F13", "F13"),
            ("0", "N0"),
            ("9", "N9"),
            ("a", "A"),
            ("z", "Z"),
            ("-", "MINUS"),
            ("=", "EQUAL"),
            ("[", "LBKT"),
            ("]", "RBKT"),
            ("\\", "BSLH"),
            (";", "SEMI"),
            ("'", "SQT"),
            ("`", "GRAVE"),
            (",", "COMMA"),
            (".", "DOT"),
            ("/", "FSLH"),
            ("@", "AT"),
            ("#", "HASH"),
            ("$", "DLLR"),
            ("%", "PRCNT"),
            ("^", "CARET"),
            ("&", "AMPS"),
            ("*", "ASTRK"),
            ("(", "LPAR"),
            (")", "RPAR"),
            ("_", "UNDER"),
            ("+", "PLUS"),
            ("{", "LBRC"),
            ("}", "RBRC"),
            ("|", "PIPE"),
            (":", "COLON"),
            ("\"", "DQT"),
            ("~", "TILDE"),
            ("<", "LT"),
            (">", "GT"),
            ("?", "QMARK"),
            ("caps_lock", "CAPS"),
            ("print", "PSCRN"),
            ("menu", "K_APP"),
            ("xf86audioraisevolume", "C_VOL_UP"),
            ("xf86audiomute", "C_MUTE"),
            ("back", "C_AC_BACK"),
            ("add", "KP_PLUS"),
        ];
        for (key, want) in cases {
            assert_eq!(keystroke_to_zmk(key, NONE).as_deref(), Some(want), "key {key:?}");
        }
    }

    #[test]
    fn keystroke_unknown_keys() {
        for key in ["", "f0", "f25", "f01", "function", "fn", "é", "xf86unknown", "begin", "ab"] {
            assert_eq!(keystroke_to_zmk(key, NONE), None, "key {key:?}");
        }
    }

    // Regression tests for the independent tester's findings.

    #[test]
    fn f_key_plus_sign_rejected() {
        for key in ["f+05", "F+1", "f+24", "f+5", "f-1", "f 5", "f５"] {
            assert_eq!(keystroke_to_zmk(key, NONE), None, "{key:?}");
        }
    }

    #[test]
    fn underscore_query_spec_tiers() {
        let c = cat();
        let h = &c.search("_", 5)[0];
        assert!(h.name.contains('_'), "top hit for '_' is {h:?}, spec says alias substring > description");
        // Every alias-substring hit ranks above the description match, and
        // UNDER is still the best description match.
        let all = c.search("_", 1000);
        let under = c.find("UNDER").unwrap();
        let pos = all.iter().position(|h| h.index == under).expect("UNDER found");
        assert_eq!(all[pos].name, "UNDER");
        assert!(pos > 0 && all[..pos].iter().all(|h| h.name.contains('_')), "{:?}", &all[..pos]);
        assert!(all[pos + 1..].iter().all(|h| h.score < all[pos].score));
    }

    #[test]
    fn alt_query_follows_spec_tiers() {
        // Decision: SPEC.md ranks alias prefix above alias substring, so the
        // prefix match ALT_ERASE comes before the substring matches LALT/RALT.
        let c = cat();
        let names = top_names(&c, "alt", 3);
        assert_eq!(names, vec!["ALT_ERASE", "LALT", "RALT"]);
        assert_eq!(top(&c, "lalt").name, "LALT");
        assert_eq!(top(&c, "shift").name, "LSHIFT");
        assert_eq!(top(&c, "ctrl").name, "LCTRL");
    }

    #[test]
    fn sharp_s_does_not_match_ss() {
        let c = cat();
        let hits = c.search("ß", 5);
        assert!(hits.is_empty(), "{:?}", hits.iter().map(|h| &h.name).collect::<Vec<_>>());
        assert_eq!(c.find("ß"), None);
        // Non-ASCII symbols and descriptions still match.
        assert_eq!(top(&c, "⮐").name, "RET");
        assert_eq!(top(&c, "ひらがな").index, c.find("LANG4").unwrap());
    }

    #[test]
    fn keysyms_with_zmk_equivalents_map() {
        let c = cat();
        assert!(c.find("K_EXEC").is_some() && c.find("K_SELECT").is_some() && c.find("CLEAR").is_some());
        assert_eq!(keystroke_to_zmk("execute", NONE).as_deref(), Some("K_EXEC"));
        assert_eq!(keystroke_to_zmk("select", NONE).as_deref(), Some("K_SELECT"));
        assert_eq!(keystroke_to_zmk("clear", NONE).as_deref(), Some("CLEAR"));
    }

    /// Tester regression: Ubuntu's stock keymap (evdev rules, xkeyboard-config
    /// `symbols/inet`) binds <FK13>..<FK18> to XF86Tools, XF86Launch5..9, and
    /// GPUI reports the lowercased keysym name.
    #[test]
    fn ubuntu_f13_to_f18_as_gpui_reports_them() {
        let none = Mods { ctrl: false, shift: false, alt: false, gui: false };
        let cases = [
            ("xf86tools", "F13"),
            ("xf86launch5", "F14"),
            ("xf86launch6", "F15"),
            ("xf86launch7", "F16"),
            ("xf86launch8", "F17"),
            ("xf86launch9", "F18"),
        ];
        for (k, want) in cases {
            assert_eq!(keystroke_to_zmk(k, none).as_deref(), Some(want), "{k}");
        }
    }

    #[test]
    fn ubuntu_f20_to_f23_and_modifiers() {
        let cases = [
            ("xf86audiomicmute", "F20"),
            ("xf86touchpadtoggle", "F21"),
            ("xf86touchpadon", "F22"),
            ("xf86touchpadoff", "F23"),
        ];
        for (k, want) in cases {
            assert_eq!(keystroke_to_zmk(k, NONE).as_deref(), Some(want), "{k}");
        }
        // Ctrl+F13 keeps the modifier.
        let ctrl = Mods { ctrl: true, ..NONE };
        assert_eq!(keystroke_to_zmk("xf86tools", ctrl).as_deref(), Some("LC(F13)"));
        // Shift+Super+F23 (the "Copilot" key) selects level 2, XF86Assistant.
        let shift_gui = Mods { shift: true, gui: true, ..NONE };
        assert_eq!(keystroke_to_zmk("xf86assistant", shift_gui).as_deref(), Some("LS(LG(F23))"));
        // F19 and F24 are NoSymbol in the stock keymap: nothing to map.
        assert_eq!(keystroke_to_zmk("nosymbol", NONE), None);
    }

    /// Tester regression: Japanese/Korean keys as GPUI reports them (keycodes
    /// 98..131 are outside `guess_ascii`, so the lowercased keysym name).
    #[test]
    fn cjk_keys_as_gpui_reports_them() {
        let c = KeycodeCatalog::bundled();
        let none = Mods { ctrl: false, shift: false, alt: false, gui: false };
        let cases = [
            ("henkan_mode", "INT4"),
            ("muhenkan", "INT5"),
            ("hiragana_katakana", "INT2"),
            ("hangul", "LANG1"),
            ("hangul_hanja", "LANG2"),
            ("katakana", "LANG3"),
            ("hiragana", "LANG4"),
            ("yen", "INT3"),
            ("zenkaku_hankaku", "LANG5"),
        ];
        for (k, want) in cases {
            let got = keystroke_to_zmk(k, none);
            assert!(got.is_some(), "{k} unmapped");
            assert_eq!(got.as_deref().and_then(|g| c.find(g)), c.find(want), "{k} -> {got:?}");
        }
    }

    /// Every GPUI key name this module knows about.
    fn all_known_keys() -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        keys.extend(('a'..='z').map(String::from));
        keys.extend(('0'..='9').map(String::from));
        keys.extend((1..=24).map(|n| format!("f{n}")));
        keys.extend(NAMED_KEYS.iter().map(|(k, _)| k.to_string()));
        keys.extend(PUNCTUATION.iter().map(|(k, _)| k.to_string()));
        keys.extend(SHIFTED_SYMBOLS.iter().map(|(k, _)| k.to_string()));
        keys.extend(MODIFIER_KEYS.iter().map(|(k, _, _)| k.to_string()));
        keys
    }

    /// Split "LC(LS(T))" into (["LC", "LS"], "T").
    fn unwrap_mods(s: &str) -> (Vec<&str>, &str) {
        let mut wrappers = Vec::new();
        let mut rest = s;
        while let Some(open) = rest.find('(') {
            assert!(rest.ends_with(')'), "{s}");
            wrappers.push(&rest[..open]);
            rest = &rest[open + 1..rest.len() - 1];
        }
        (wrappers, rest)
    }

    #[test]
    fn every_returned_name_exists_in_catalogue() {
        let c = cat();
        for (_, zmk) in NAMED_KEYS.iter().chain(PUNCTUATION).chain(SHIFTED_SYMBOLS) {
            assert!(c.find(zmk).is_some(), "{zmk} not in catalogue");
        }
        for (_, zmk, _) in MODIFIER_KEYS {
            assert!(c.find(zmk).is_some(), "{zmk} not in catalogue");
        }
        // The modifier functions are documented in the raw data as "LC(code)" etc.
        for f in ["LC", "LS", "LA", "LG"] {
            assert!(KEYCODES_JSON.contains(&format!("\"{f}(code)\"")), "{f}");
        }
        let mut checked = 0;
        for key in all_known_keys() {
            for bits in 0..16u8 {
                let mods = Mods {
                    ctrl: bits & 1 != 0,
                    shift: bits & 2 != 0,
                    alt: bits & 4 != 0,
                    gui: bits & 8 != 0,
                };
                let out = keystroke_to_zmk(&key, mods).unwrap_or_else(|| panic!("{key:?} unmapped"));
                let (wrappers, base) = unwrap_mods(&out);
                assert!(c.find(base).is_some(), "{key:?} -> {out}: {base} not in catalogue");
                // Order is LC, LS, LA, LG outermost first, each at most once.
                let order = ["LC", "LS", "LA", "LG"];
                let positions: Vec<usize> = wrappers
                    .iter()
                    .map(|w| order.iter().position(|o| o == w).expect("known wrapper"))
                    .collect();
                assert!(positions.windows(2).all(|p| p[0] < p[1]), "{out}");
                checked += 1;
            }
        }
        assert!(checked > 2000);
    }
}
