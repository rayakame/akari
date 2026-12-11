// Names Discord's users commonly type that iamcal's, gemoji's and Unicode's names don't hold or
// only hold inside a longer name (`:slight_smile:`, `:hugging:`): Akari's own list, for search.
pub(super) static ALIASES: &[(&str, &[&str])] = &[
    ("🙂", &["slight_smile"]),
    ("🙁", &["slight_frown"]),
    ("☹️", &["frowning2"]),
    ("🤒", &["thermometer_face"]),
    ("☠️", &["skull_crossbones"]),
    ("🤗", &["hugging"]),
    ("🤞", &["fingers_crossed"]),
    ("🖐️", &["hand_splayed"]),
    ("🕴️", &["levitate"]),
    ("🗨️", &["speech_left"]),
    ("🗯️", &["anger_right"]),
    ("🥀", &["wilted_rose"]),
    ("🥖", &["french_bread"]),
    ("🥂", &["champagne_glasses"]),
    ("🥇", &["first_place"]),
    ("🥈", &["second_place"]),
    ("🥉", &["third_place"]),
    ("🏎️", &["race_car"]),
    ("🌧️", &["cloud_rain"]),
    ("🌨️", &["cloud_snow"]),
    ("🌩️", &["cloud_lightning"]),
    ("⛈️", &["thunder_cloud_rain"]),
    ("🌤️", &["white_sun_small_cloud"]),
    ("🌥️", &["white_sun_cloud"]),
    ("🌦️", &["white_sun_rain_cloud"]),
    ("🛠️", &["tools"]),
    ("⚒️", &["hammer_pick"]),
    ("⏯️", &["play_pause"]),
    ("⏭️", &["track_next"]),
    ("⏮️", &["track_previous"]),
    ("🏳️", &["flag_white"]),
    ("🏴", &["flag_black"]),
];

pub(super) fn of(emoji: &str) -> &'static [&'static str] {
    ALIASES
        .iter()
        .find(|(listed, _)| *listed == emoji)
        .map_or(&[], |(_, names)| names)
}
