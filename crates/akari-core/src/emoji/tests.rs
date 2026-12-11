use super::*;

fn emoji(text: &str) -> UnicodeEmoji {
    UnicodeEmoji::get(text).unwrap()
}

fn listed(newest: EmojiVersion) -> Vec<UnicodeEmoji> {
    unicode_groups(newest)
        .into_iter()
        .flat_map(|group| group.emojis)
        .collect()
}

// Unicode 18.0's emoji-test.txt without skin-toned variants and components: a new crate version
// that changes the data shows here first.
#[test]
fn the_catalog_is_unicode_18s() {
    assert_eq!(EmojiVersion::NEWEST, EmojiVersion::new(18, 0));
    let all = listed(EmojiVersion::NEWEST);
    assert_eq!(all.len(), 1923);
    assert!(
        all.iter()
            .any(|emoji| emoji.version() == EmojiVersion::NEWEST)
    );
}

#[test]
fn groups_come_in_cldr_order_each_in_unicodes_order() {
    let groups = unicode_groups(EmojiVersion::NEWEST);

    let order: Vec<EmojiGroup> = groups.iter().map(|group| group.group).collect();
    assert_eq!(order, EmojiGroup::ALL);
    let first: Vec<&str> = groups[0].emojis[..5].iter().map(|e| e.as_str()).collect();
    assert_eq!(first, ["😀", "😃", "😄", "😁", "😆"]);
    let flags: Vec<&str> = groups[8].emojis[..2].iter().map(|e| e.as_str()).collect();
    assert_eq!(flags, ["🏁", "🚩"]);
    for group in &groups {
        assert!(
            group
                .emojis
                .iter()
                .all(|emoji| emoji.group() == group.group)
        );
    }
}

#[test]
fn skin_toned_variants_arent_listed() {
    let all = listed(EmojiVersion::NEWEST);

    assert!(all.iter().any(|emoji| emoji.as_str() == "👍"));
    assert!(!all.iter().any(|emoji| emoji.as_str() == "👍🏽"));
    assert!(emoji("👍").takes_skin_tone());
    assert!(!emoji("😀").takes_skin_tone());
}

// A host leaves out what its font can't draw: emoji newer than the version it gives.
#[test]
fn emoji_newer_than_the_hosts_version_are_left_out() {
    let cutoff = EmojiVersion::new(15, 0);
    let all = listed(cutoff);

    assert!(all.iter().all(|emoji| emoji.version() <= cutoff));
    assert!(all.iter().any(|emoji| emoji.as_str() == "🫠"), "14.0 stays");
    assert!(all.iter().any(|emoji| emoji.as_str() == "🫨"), "15.0 stays");
    assert!(!all.iter().any(|emoji| emoji.as_str() == "🫩"), "16.0 goes");
    assert!(all.len() < listed(EmojiVersion::NEWEST).len());
}

#[test]
fn a_group_the_cutoff_empties_is_left_out() {
    let groups = unicode_groups(EmojiVersion::new(0, 0));

    assert!(groups.is_empty());
}

// gemoji's first word; without one iamcal's first word, its hyphens written as underscores, else
// Unicode's name; a flag and a tone by Akari's rule.
#[test]
fn the_shown_name_is_gemojis_word_else_iamcals() {
    let cases = [
        ("👍", "thumbsup"),
        ("😆", "laughing"),
        ("💯", "100"),
        ("💖", "sparkling_heart"),
        ("❤\u{fe0f}", "heart"),
        ("🇩🇪", "flag_de"),
        ("🇺🇸", "flag_us"),
        (
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "england",
        ),
        ("🙍\u{200d}♂\u{fe0f}", "frowning_man"),
        ("🤔", "thinking"),
        ("🤣", "rofl"),
        ("💩", "hankey"),
        ("#\u{fe0f}\u{20e3}", "hash"),
        ("©\u{fe0f}", "copyright"),
        ("\u{1faeb}", "cracking_face"),
        ("🦖", "t_rex"),
        ("🐦\u{200d}🔥", "phoenix"),
        ("🧑\u{200d}🧑\u{200d}🧒", "family_adult_adult_child"),
        ("👍🏽", "thumbsup_tone3"),
        ("🧑🏻\u{200d}🤝\u{200d}🧑🏼", "people_holding_hands_tone1_tone2"),
    ];
    for (text, name) in cases {
        assert_eq!(emoji(text).name(), name, "{text}");
    }
}

// iamcal's names, Akari's aliases, then gemoji's codes, each once and never the shown name.
#[test]
fn other_short_codes_leave_the_name_out() {
    let codes = |text: &str| emoji(text).shortcodes().collect::<Vec<_>>();

    assert_eq!(codes("👍"), ["+1"]);
    assert_eq!(codes("😆"), ["satisfied"]);
    assert_eq!(codes("🇩🇪"), ["de"]);
    assert_eq!(codes("💩"), ["poop", "shit"]);
    assert_eq!(codes("🙂"), ["slight_smile"]);
    assert_eq!(codes("🤗"), ["hugging_face", "hugging"]);
    assert_eq!(codes("🤔"), ["thinking_face"]);
    assert_eq!(codes("🙍\u{200d}♂\u{fe0f}"), ["man_frowning"]);
    assert!(codes("😀").is_empty());
    assert!(codes("\u{1faeb}").is_empty());
    assert!(codes("👍🏽").is_empty());
}

// The hover card's and the tooltips' name: the picker's, for what the message parser counts as
// one emoji.
#[test]
fn a_shortcode_is_the_shown_name_of_one_emoji() {
    for (text, name) in [
        ("😀", "grinning"),
        ("🍕", "pizza"),
        ("👍", "thumbsup"),
        ("👍🏽", "thumbsup_tone3"),
        ("👋🏿", "wave_tone5"),
        ("🇩🇪", "flag_de"),
        ("🇯🇵", "flag_jp"),
        ("🇦", "regional_indicator_a"),
        ("❤️", "heart"),
        ("✔️", "heavy_check_mark"),
        ("👨‍💻", "man_technologist"),
        ("🧑🏻‍🤝‍🧑🏼", "people_holding_hands_tone1_tone2"),
        ("🫱🏻‍🫲🏿", "handshake_tone1_tone5"),
        ("1️⃣", "one"),
        ("🙂‍↔️", "head_shaking_horizontally"),
    ] {
        assert_eq!(shortcode(text).as_deref(), Some(name), "{text}");
    }
    // The parser's rule: a text-presentation symbol without its variation selector is text, and
    // so are ©, ® and ™.
    for text in [
        "a",
        "",
        "™",
        "©",
        "®\u{fe0f}",
        "😀😀",
        "1",
        "❤",
        "✔",
        "▶",
        "♥",
        "☀",
        "⚠",
    ] {
        assert_eq!(shortcode(text), None, "{text:?}");
    }
}

#[test]
fn a_reaction_shortcode_matches_unqualified_unicode_reactions() {
    for (text, name) in [
        ("👍", "thumbsup"),
        ("🇦", "regional_indicator_a"),
        ("⚧", "transgender_symbol"),
        ("👁\u{200d}🗨", "eye_speech_bubble"),
        ("❤", "heart"),
        ("✔", "heavy_check_mark"),
    ] {
        assert_eq!(reaction_shortcode(text).as_deref(), Some(name), "{text:?}");
    }
    for text in ["a", "", "©", "©\u{fe0f}", "®", "™", "😀😀"] {
        assert_eq!(reaction_shortcode(text), None, "{text:?}");
    }
}

// The table is iamcal's master at e77759c2 (Emoji 17.0): every emoji the catalog lists but the
// nine of Emoji 18.0. A new crate or table version shows here first.
#[test]
fn every_listed_emoji_has_iamcals_names_but_emoji_18s() {
    let without: Vec<UnicodeEmoji> = listed(EmojiVersion::NEWEST)
        .into_iter()
        .filter(|emoji| short_names(emoji.as_str()).is_empty())
        .collect();

    assert_eq!(without.len(), 9, "{without:?}");
    assert!(
        without
            .iter()
            .all(|emoji| emoji.version() == EmojiVersion::new(18, 0))
    );
}

// A binary search needs the order; a key the catalog doesn't list in that form would never be
// found.
#[test]
fn the_tables_name_listed_emoji_in_their_listed_form() {
    let keys: Vec<&str> = names::SHORT_NAMES.iter().map(|(emoji, _)| *emoji).collect();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]));
    for key in keys
        .into_iter()
        .chain(aliases::ALIASES.iter().map(|(emoji, _)| *emoji))
    {
        assert_eq!(UnicodeEmoji::get(key).map(UnicodeEmoji::as_str), Some(key));
    }
}

// An alias is a name no listed emoji has otherwise, Unicode's included, and no other alias, so
// typing it finds its emoji first.
#[test]
fn aliases_are_names_of_their_own() {
    let mut taken = std::collections::HashSet::new();
    for emoji in listed(EmojiVersion::NEWEST) {
        taken.insert(emoji.name().into_owned());
        taken.insert(search_key(emoji.cldr_name()));
        taken.extend(
            short_names(emoji.as_str())
                .iter()
                .map(|name| (*name).to_owned()),
        );
        taken.extend(emoji.0.shortcodes().map(str::to_owned));
    }

    for (emoji, names) in aliases::ALIASES {
        for name in *names {
            assert!(taken.insert((*name).to_owned()), "{emoji} {name}");
        }
    }
}

#[test]
fn an_emoji_has_its_cldr_name_group_and_version() {
    let up = emoji("👍");

    assert_eq!(up.cldr_name(), "thumbs up");
    assert_eq!(up.group(), EmojiGroup::PeopleAndBody);
    assert_eq!(up.version(), EmojiVersion::new(0, 6));
    assert_eq!(emoji("🇩🇪").cldr_name(), "flag: Germany");
    assert_eq!(emoji("🫠").version(), EmojiVersion::new(14, 0));
}

#[test]
fn an_unqualified_emoji_is_found_as_the_qualified_one() {
    assert_eq!(emoji("❤").as_str(), "❤\u{fe0f}");
    assert_eq!(emoji("👍🏽").as_str(), "👍🏽");
    assert!(UnicodeEmoji::get("a").is_none());
    assert!(UnicodeEmoji::get("").is_none());
    assert!(UnicodeEmoji::get("\u{1f1e6}").is_none(), "a lone letter");
}

#[test]
fn versions_order_by_major_then_minor() {
    assert!(EmojiVersion::new(13, 1) > EmojiVersion::new(13, 0));
    assert!(EmojiVersion::new(13, 0) > EmojiVersion::new(5, 0));
    assert!(EmojiVersion::new(0, 7) > EmojiVersion::new(0, 6));
}

// Separators count on neither side; a word's start comes from the underscored forms alone.
#[test]
fn a_name_ranks_by_its_form_without_separators_too() {
    let rank = |query: &str, key: &str| Query::new(query).and_then(|query| query.rank(key));

    assert_eq!(rank("hearteyes", "heart_eyes"), Some(Match::Exact));
    assert_eq!(rank("hearte", "heart_eyes"), Some(Match::Prefix));
    assert_eq!(rank("rtey", "heart_eyes"), Some(Match::Contains));
    assert_eq!(rank("eyes", "heart_eyes"), Some(Match::WordPrefix));
    assert_eq!(rank("blob wave", "blobwave"), Some(Match::Exact));
    assert_eq!(rank("blob-w", "blob_wave"), Some(Match::Prefix));
    assert_eq!(rank("heartx", "heart_eyes"), None);
}

// The catalog's names, worked out once, rank as each name does.
#[test]
fn a_catalog_emoji_ranks_as_its_best_name() {
    let names: Vec<(UnicodeEmoji, &SearchNames)> = searchable().collect();
    assert_eq!(names.len(), listed(EmojiVersion::NEWEST).len());
    let (heart_eyes, of) = names
        .iter()
        .find(|(emoji, _)| emoji.as_str() == "😍")
        .unwrap();
    assert_eq!(heart_eyes.name(), "heart_eyes");

    for (typed, best) in [
        ("hearteyes", Some(Match::Exact)),
        ("heart eyes", Some(Match::Exact)),
        ("smiling_face_with", Some(Match::Prefix)),
        ("eyes", Some(Match::WordPrefix)),
        ("rteye", Some(Match::Contains)),
        ("pizza", None),
    ] {
        let query = Query::new(typed).unwrap();
        assert_eq!(query.rank_unicode(of), best, "{typed}");
    }
}

// Worked out once, every catalog emoji ranks as its names do one by one, for any query.
#[test]
fn the_worked_out_names_rank_as_the_names_themselves() {
    for typed in [
        "a",
        "e",
        "smile",
        "heart eyes",
        "hearteyes",
        "+",
        "+1",
        "-",
        "-1",
        "1",
        "flag: germany",
        "flag_de",
        "slight_smile",
        "thinking",
        "hugs",
        "man-frowning",
        "tm",
        "zz",
        "_",
    ] {
        let query = Query::new(typed).unwrap();
        for (emoji, names) in searchable() {
            let one_by_one = [emoji.name(), Cow::Owned(search_key(emoji.cldr_name()))]
                .into_iter()
                .chain(emoji.shortcodes().map(Cow::Borrowed))
                .filter_map(|name| query.rank(&name))
                .min();
            assert_eq!(query.rank_unicode(names), one_by_one, "{typed} {emoji:?}");
        }
    }
}

#[test]
fn signed_shortcodes_match_without_flooding_or_false_exact_matches() {
    let rank = |query: &str, key: &str| Query::new(query).and_then(|query| query.rank(key));

    assert!(Query::new("?").is_none());
    assert_eq!(rank("+", "+1"), Some(Match::Prefix));
    assert_eq!(rank("+", "heart_eyes"), None);
    assert_eq!(rank("+1", "+1"), Some(Match::Exact));
    assert_eq!(rank("+1", "100"), None);
    assert_eq!(rank("+1", "-1"), None);
    assert_eq!(rank("-", "-1"), Some(Match::Prefix));
    assert_eq!(rank("-", "heart_eyes"), None);
    assert_eq!(rank("-1", "-1"), Some(Match::Exact));
    assert_eq!(rank("-1", "100"), None);
    assert_eq!(rank("-1", "+1"), None);
    assert_eq!(rank("1", "-1"), Some(Match::Contains));
    assert_eq!(rank("1", "+1"), Some(Match::Contains));
    assert_eq!(rank("blob-w", "blob_wave"), Some(Match::Prefix));
    assert_eq!(rank("man-frowning", "man_frowning"), Some(Match::Exact));
}

#[test]
fn rank_into_finds_a_prefix_among_repeated_words_and_reuses_its_buffer() {
    let key = "a_".repeat(5_000);
    let miss = format!("{}b", "a".repeat(2_500));
    let hit = format!("{}a", "a".repeat(2_500));
    let mut bare_buf = String::new();

    let miss_query = Query::new(&miss).unwrap();
    assert_eq!(miss_query.rank_into(&key, &mut bare_buf), None);

    let hit_query = Query::new(&hit).unwrap();
    assert_eq!(
        hit_query.rank_into(&key, &mut bare_buf),
        Some(Match::Prefix)
    );
    assert_eq!(hit_query.rank_into("heart_eyes", &mut bare_buf), None);

    let reused = Query::new("hearteyes").unwrap();
    assert_eq!(
        reused.rank_into("heart_eyes", &mut bare_buf),
        Some(Match::Exact)
    );
}

#[test]
fn leading_and_trailing_separators_preserve_match_tiers() {
    let rank = |query: &str, key: &str| Query::new(query).and_then(|query| query.rank(key));

    for key in [
        "_heart_eyes",
        "heart_eyes_",
        "___heart_eyes___",
        "__heart__eyes__",
    ] {
        assert_eq!(rank("hearteyes", key), Some(Match::Exact), "{key}");
        assert_eq!(rank("hearte", key), Some(Match::Prefix), "{key}");
        assert_eq!(rank("eyes", key), Some(Match::WordPrefix), "{key}");
        assert_eq!(rank("rtey", key), Some(Match::Contains), "{key}");
    }
}

#[test]
fn a_skin_tone_is_its_modifier_and_back() {
    let modifiers: Vec<&str> = SkinTone::ALL.iter().map(|tone| tone.modifier()).collect();
    assert_eq!(
        modifiers,
        [
            "",
            "\u{1f3fb}",
            "\u{1f3fc}",
            "\u{1f3fd}",
            "\u{1f3fe}",
            "\u{1f3ff}"
        ]
    );
    for tone in SkinTone::ALL {
        assert_eq!(SkinTone::from_modifier(tone.modifier()), Some(tone));
    }
    assert_eq!(SkinTone::from_modifier("x"), None);
    assert_eq!(SkinTone::from_modifier("\u{1f3fb}\u{1f3fb}"), None);
    assert_eq!(SkinTone::default(), SkinTone::Default);
}

#[test]
fn an_emoji_that_takes_a_tone_comes_in_it() {
    let medium = SkinTone::Medium;

    assert_eq!(emoji("👍").with_skin_tone(medium).as_str(), "👍🏽");
    assert_eq!(emoji("✋").with_skin_tone(medium).as_str(), "✋🏽");
    // The toned form of a text-default emoji has no variation selector.
    assert_eq!(emoji("☝\u{fe0f}").with_skin_tone(medium).as_str(), "☝🏽");
    assert_eq!(
        emoji("🏌\u{fe0f}\u{200d}♂\u{fe0f}")
            .with_skin_tone(medium)
            .as_str(),
        "🏌🏽\u{200d}♂\u{fe0f}"
    );
    assert_eq!(emoji("👍🏽").with_skin_tone(SkinTone::Default).as_str(), "👍");
    assert_eq!(emoji("👍🏽").with_skin_tone(SkinTone::Dark).as_str(), "👍🏿");
}

// As in Discord's picker: two-person emoji keep their default form, whatever the tone.
#[test]
fn two_person_emoji_and_toneless_ones_stay_as_they_are() {
    for text in ["🤝", "🧑\u{200d}🤝\u{200d}🧑", "👫", "💏", "😀", "🇩🇪"] {
        let found = emoji(text);
        assert!(!found.takes_skin_tone(), "{text}");
        assert_eq!(found.with_skin_tone(SkinTone::Dark), found, "{text}");
    }
}

// Older emoji got their tones by Emoji 4.0, which every host's font draws.
#[test]
fn every_one_person_emoji_has_its_five_tones_named_after_it() {
    let listed = listed(EmojiVersion::NEWEST);
    let toned: Vec<UnicodeEmoji> = listed
        .iter()
        .copied()
        .filter(|emoji| emoji.takes_skin_tone())
        .collect();
    let two_people = listed
        .iter()
        .filter(|emoji| emoji.0.skin_tones().is_some() && !emoji.takes_skin_tone())
        .count();

    assert_eq!(toned.len(), 313);
    assert_eq!(two_people, 19);
    for base in toned {
        for (number, tone) in SkinTone::ALL.into_iter().enumerate().skip(1) {
            let form = base.with_skin_tone(tone);
            assert_ne!(form, base);
            assert_eq!(form.default_tone(), base);
            assert_eq!(form.name(), format!("{}_tone{number}", base.name()));
            let dated = base.version().max(EmojiVersion::new(4, 0));
            assert!(form.version() <= dated, "{}", form.as_str());
        }
    }
}
