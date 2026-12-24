//! Kinds of media files, by extension.

/// Music.
pub const AUDIO: &[&str] = &[
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "aac", "alac", "wav", "wave", "aif", "aiff", "aifc", "caf", "mka", "wma", "ape", "wv",
    "mpc", "mp2", "spx", "tta", "dsf", "dff",
];

/// Video.
pub const VIDEO: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "avi", "mov", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts", "mts", "3gp", "ogv", "vob", "divx", "asf",
];
