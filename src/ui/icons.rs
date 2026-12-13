use std::borrow::Cow;
use std::time::Duration;

use gpui::{
    AssetSource, IntoElement, Result, Rgba, SharedString, Styled, TimedTransformation,
    Transformation, px, svg,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Music,
    Music2,
    Search,
    X,
    ChevronLeft,
    ChevronRight,
    Play,
    Pause,
    Loader,
    SkipBack,
    SkipForward,
    Shuffle,
    Repeat,
    Repeat1,
    VolumeX,
    Volume1,
    Volume2,
    ListMusic,
    MicVocal,
    Plus,
    Check,
    Trash2,
    ArrowUpDown,
    Clock,
    Home,
    Sparkles,
    RefreshCw,
    TrendingUp,
    Disc3,
    Users,
}

impl Icon {
    pub const ALL: [Self; 30] = [
        Self::Music,
        Self::Music2,
        Self::Search,
        Self::X,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::Play,
        Self::Pause,
        Self::Loader,
        Self::SkipBack,
        Self::SkipForward,
        Self::Shuffle,
        Self::Repeat,
        Self::Repeat1,
        Self::VolumeX,
        Self::Volume1,
        Self::Volume2,
        Self::ListMusic,
        Self::MicVocal,
        Self::Plus,
        Self::Check,
        Self::Trash2,
        Self::ArrowUpDown,
        Self::Clock,
        Self::Home,
        Self::Sparkles,
        Self::RefreshCw,
        Self::TrendingUp,
        Self::Disc3,
        Self::Users,
    ];

    pub const fn asset_path(self) -> &'static str {
        match self {
            Self::Music => "icons/music.svg",
            Self::Music2 => "icons/music-2.svg",
            Self::Search => "icons/search.svg",
            Self::X => "icons/x.svg",
            Self::ChevronLeft => "icons/chevron-left.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::Play => "icons/play.svg",
            Self::Pause => "icons/pause.svg",
            Self::Loader => "icons/loader.svg",
            Self::SkipBack => "icons/skip-back.svg",
            Self::SkipForward => "icons/skip-forward.svg",
            Self::Shuffle => "icons/shuffle.svg",
            Self::Repeat => "icons/repeat.svg",
            Self::Repeat1 => "icons/repeat-1.svg",
            Self::VolumeX => "icons/volume-x.svg",
            Self::Volume1 => "icons/volume-1.svg",
            Self::Volume2 => "icons/volume-2.svg",
            Self::ListMusic => "icons/list-music.svg",
            Self::MicVocal => "icons/mic-vocal.svg",
            Self::Plus => "icons/plus.svg",
            Self::Check => "icons/check.svg",
            Self::Trash2 => "icons/trash-2.svg",
            Self::ArrowUpDown => "icons/arrow-up-down.svg",
            Self::Clock => "icons/clock.svg",
            Self::Home => "icons/home.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::RefreshCw => "icons/refresh-cw.svg",
            Self::TrendingUp => "icons/trending-up.svg",
            Self::Disc3 => "icons/disc-3.svg",
            Self::Users => "icons/users.svg",
        }
    }

    pub const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Music => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>"##,
            Self::Music2 => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="18" r="4"/><path d="M12 18V2l7 4"/></svg>"##,
            Self::Search => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg>"##,
            Self::X => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"##,
            Self::ChevronLeft => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"##,
            Self::ChevronRight => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"##,
            Self::Play => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#000000" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 3 20 12 6 21 6 3"/></svg>"##,
            Self::Pause => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#000000" stroke="#000000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>"##,
            Self::Loader => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2v4"/><path d="m16.2 7.8 2.9-2.9"/><path d="M18 12h4"/><path d="m16.2 16.2 2.9 2.9"/><path d="M12 18v4"/><path d="m4.9 19.1 2.9-2.9"/><path d="M2 12h4"/><path d="m4.9 4.9 2.9 2.9"/></svg>"##,
            Self::SkipBack => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#000000" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="19 20 9 12 19 4 19 20"/><line x1="5" x2="5" y1="19" y2="5"/></svg>"##,
            Self::SkipForward => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#000000" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/></svg>"##,
            Self::Shuffle => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m18 14 4 4-4 4"/><path d="m18 2 4 4-4 4"/><path d="M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22"/><path d="M2 6h1.972a4 4 0 0 1 3.6 2.2"/><path d="M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45"/></svg>"##,
            Self::Repeat => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/></svg>"##,
            Self::Repeat1 => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/><path d="M11 10h1v4"/></svg>"##,
            Self::VolumeX => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><line x1="22" x2="16" y1="9" y2="15"/><line x1="16" x2="22" y1="9" y2="15"/></svg>"##,
            Self::Volume1 => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/></svg>"##,
            Self::Volume2 => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/><path d="M19.364 18.364a9 9 0 0 0 0-12.728"/></svg>"##,
            Self::ListMusic => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15V6"/><path d="M18.5 18a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Z"/><path d="M12 12H3"/><path d="M16 6H3"/><path d="M12 18H3"/></svg>"##,
            Self::MicVocal => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m11 7.601-5.994 8.19a1 1 0 0 0 .1 1.298l.817.818a1 1 0 0 0 1.314.087L15.09 12"/><path d="M16.5 21.174C15.5 20.5 14.372 20 13 20c-2.058 0-3.928 2.356-6 2-2.072-.356-2.775-3.369-1.5-4.5"/><circle cx="16" cy="7" r="5"/></svg>"##,
            Self::Plus => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="M12 5v14"/></svg>"##,
            Self::Check => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>"##,
            Self::Trash2 => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/></svg>"##,
            Self::ArrowUpDown => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21 16-4 4-4-4"/><path d="M17 20V4"/><path d="m3 8 4-4 4 4"/><path d="M7 4v16"/></svg>"##,
            Self::Clock => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>"##,
            Self::Home => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>"##,
            Self::Sparkles => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/><path d="M20 3v4"/><path d="M22 5h-4"/><path d="M4 17v2"/><path d="M5 18H3"/></svg>"##,
            Self::RefreshCw => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/></svg>"##,
            Self::TrendingUp => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="22 7 13.5 15.5 8.5 10.5 2 17"/><polyline points="16 7 22 7 22 13"/></svg>"##,
            Self::Disc3 => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M6 12c0-1.7.7-3.2 1.8-4.2"/><circle cx="12" cy="12" r="2"/><path d="M18 12c0 1.7-.7 3.2-1.8 4.2"/></svg>"##,
            Self::Users => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>"##,
        }
    }
}

pub struct EmbeddedIcons;

impl AssetSource for EmbeddedIcons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let icon = match path {
            "icons/music.svg" => Some(Icon::Music),
            "icons/music-2.svg" => Some(Icon::Music2),
            "icons/search.svg" => Some(Icon::Search),
            "icons/x.svg" => Some(Icon::X),
            "icons/chevron-left.svg" => Some(Icon::ChevronLeft),
            "icons/chevron-right.svg" => Some(Icon::ChevronRight),
            "icons/play.svg" => Some(Icon::Play),
            "icons/pause.svg" => Some(Icon::Pause),
            "icons/loader.svg" => Some(Icon::Loader),
            "icons/skip-back.svg" => Some(Icon::SkipBack),
            "icons/skip-forward.svg" => Some(Icon::SkipForward),
            "icons/shuffle.svg" => Some(Icon::Shuffle),
            "icons/repeat.svg" => Some(Icon::Repeat),
            "icons/repeat-1.svg" => Some(Icon::Repeat1),
            "icons/volume-x.svg" => Some(Icon::VolumeX),
            "icons/volume-1.svg" => Some(Icon::Volume1),
            "icons/volume-2.svg" => Some(Icon::Volume2),
            "icons/list-music.svg" => Some(Icon::ListMusic),
            "icons/mic-vocal.svg" => Some(Icon::MicVocal),
            "icons/plus.svg" => Some(Icon::Plus),
            "icons/check.svg" => Some(Icon::Check),
            "icons/trash-2.svg" => Some(Icon::Trash2),
            "icons/arrow-up-down.svg" => Some(Icon::ArrowUpDown),
            "icons/clock.svg" => Some(Icon::Clock),
            "icons/home.svg" => Some(Icon::Home),
            "icons/sparkles.svg" => Some(Icon::Sparkles),
            "icons/refresh-cw.svg" => Some(Icon::RefreshCw),
            "icons/trending-up.svg" => Some(Icon::TrendingUp),
            "icons/disc-3.svg" => Some(Icon::Disc3),
            "icons/users.svg" => Some(Icon::Users),
            _ => None,
        };
        Ok(icon.map(|ic| Cow::Borrowed(ic.svg_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" {
            Ok(Icon::ALL
                .iter()
                .map(|ic| SharedString::new_static(ic.asset_path()))
                .collect())
        } else {
            Ok(Vec::new())
        }
    }
}

pub fn icon(kind: Icon, size_px: f32, color: Rgba) -> impl IntoElement {
    svg()
        .path(SharedString::new_static(kind.asset_path()))
        .w(px(size_px))
        .h(px(size_px))
        .flex_none()
        .text_color(color)
}

pub fn icon_spinning(kind: Icon, size_px: f32, color: Rgba) -> impl IntoElement {
    svg()
        .path(SharedString::new_static(kind.asset_path()))
        .w(px(size_px))
        .h(px(size_px))
        .flex_none()
        .text_color(color)
        .with_timed_transformation(TimedTransformation::rotation(
            Duration::from_millis(900),
            Transformation::default(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_lucide_svgs_valid() {
        let source = EmbeddedIcons;
        for ic in Icon::ALL {
            let text = std::str::from_utf8(ic.svg_bytes()).expect("utf-8 svg");
            assert!(text.starts_with("<svg "), "missing <svg prefix for {ic:?}");
            assert!(text.ends_with("</svg>"), "missing </svg> suffix for {ic:?}");
            assert!(
                text.contains(r#"viewBox="0 0 24 24""#),
                "missing 24x24 viewBox for {ic:?}"
            );
            let loaded = source.load(ic.asset_path()).unwrap().expect("embedded asset");
            assert_eq!(loaded.as_ref(), ic.svg_bytes());
        }
        assert!(source.load("icons/nonexistent.svg").unwrap().is_none());
    }
}
