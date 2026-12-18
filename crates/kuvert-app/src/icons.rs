//! Stroke icons from the mock (design/app.js ICON), served to GPUI as SVG
//! assets under `kuvert/<name>.svg`. Anything else falls through to the
//! component library assets.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

const ICONS: &[(&str, &str)] = &[
    (
        "queue",
        r#"<path d="M3.5 13h4.25l1.5 2.5h5.5l1.5-2.5h4.25"/><path d="M6 5h12l2.5 8v5a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 18v-5z"/>"#,
    ),
    (
        "log",
        r#"<path d="M9 6.5h11M9 12h11M9 17.5h11"/><path d="M4.5 6.5h.01M4.5 12h.01M4.5 17.5h.01"/>"#,
    ),
    (
        "chart",
        r#"<path d="M5 19.5v-8M11 19.5v-14M17 19.5v-6M3 19.5h18"/>"#,
    ),
    (
        "settings",
        r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"#,
    ),
    (
        "github",
        r#"<circle cx="6.5" cy="6" r="2.25"/><circle cx="6.5" cy="18" r="2.25"/><circle cx="17.5" cy="18" r="2.25"/><path d="M6.5 8.25v7.5M17.5 15.75V10a3 3 0 0 0-3-3h-3"/><path d="m13.5 5-2 2 2 2"/>"#,
    ),
    (
        "gmail",
        r#"<rect x="3.5" y="5.5" width="17" height="13" rx="2"/><path d="m4 7.5 8 5.5 8-5.5"/>"#,
    ),
    (
        "slack",
        r#"<path d="M5 9.5h15M4 14.5h15M10.5 4.5 8.5 19.5M15.5 4.5l-2 15"/>"#,
    ),
    (
        "linear",
        r#"<circle cx="12" cy="12" r="8"/><path d="M6.5 13 13 6.5M8 15.5 15.5 8M10.5 17.5l7-7"/>"#,
    ),
    (
        "claude",
        r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="m7.5 9.5 2.5 2.5-2.5 2.5M12.5 14.5h4"/>"#,
    ),
    (
        "hermes",
        r#"<rect x="4.5" y="8" width="15" height="11" rx="3"/><path d="M12 8V5.5M9.5 12.75v1.5M14.5 12.75v1.5"/><circle cx="12" cy="4.25" r="1.25"/>"#,
    ),
    ("check", r#"<path d="m5 12.5 4.5 4.5L19 7.5"/>"#),
    (
        "done",
        r#"<circle cx="12" cy="12" r="8"/><path d="m8.5 12.25 2.5 2.5 4.5-5"/>"#,
    ),
    ("x", r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"#),
    (
        "clock",
        r#"<circle cx="12" cy="12" r="8"/><path d="M12 7.75V12l3 2"/>"#,
    ),
    (
        "archive",
        r#"<rect x="3.5" y="4.5" width="17" height="4.5" rx="1"/><path d="M5.5 9v8.5a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V9M10 13h4"/>"#,
    ),
    (
        "undo",
        r#"<path d="M9 13.5 4.5 9 9 4.5"/><path d="M4.5 9h10a5 5 0 0 1 0 10H11"/>"#,
    ),
    ("up", r#"<path d="m6.5 14.5 5.5-5.5 5.5 5.5"/>"#),
    ("down", r#"<path d="m6.5 9.5 5.5 5.5 5.5-5.5"/>"#),
    ("right", r#"<path d="m9.5 6.5 5.5 5.5-5.5 5.5"/>"#),
    ("left", r#"<path d="m14.5 6.5-5.5 5.5 5.5 5.5"/>"#),
    (
        "external",
        r#"<path d="M14 4.5h5.5V10M19.5 4.5l-8 8"/><path d="M17.5 14v4.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1H10"/>"#,
    ),
    (
        "search",
        r#"<circle cx="11" cy="11" r="6"/><path d="m19.5 19.5-4.25-4.25"/>"#,
    ),
    (
        "sun",
        r#"<circle cx="12" cy="12" r="3.75"/><path d="M12 3v1.75M12 19.25V21M5.6 5.6l1.25 1.25M17.15 17.15l1.25 1.25M3 12h1.75M19.25 12H21M5.6 18.4l1.25-1.25M17.15 6.85l1.25-1.25"/>"#,
    ),
    (
        "moon",
        r#"<path d="M19.5 14.25A7.75 7.75 0 1 1 9.75 4.5a6.25 6.25 0 0 0 9.75 9.75z"/>"#,
    ),
    (
        "keyboard",
        r#"<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6.5 10h.01M10 10h.01M14 10h.01M17.5 10h.01M8 14h8"/>"#,
    ),
    ("menu", r#"<path d="M4 7h16M4 12h16M4 17h16"/>"#),
    (
        "copy",
        r#"<rect x="8.5" y="8.5" width="11" height="11" rx="2"/><path d="M15.5 8.5V6.5a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2"/>"#,
    ),
    (
        "alert",
        r#"<path d="M12 4.5 3 19.5h18z"/><path d="M12 10v4M12 16.75v.1"/>"#,
    ),
    (
        "refresh",
        r#"<path d="M19.5 11A7.5 7.5 0 0 0 6.2 7L4.5 8.75"/><path d="M4.5 4.5v4.25h4.25"/><path d="M4.5 13a7.5 7.5 0 0 0 13.3 4l1.7-1.75"/><path d="M19.5 19.5v-4.25h-4.25"/>"#,
    ),
    (
        "send",
        r#"<path d="M20 4 4 11l6.5 2.5L13 20z"/><path d="m10.5 13.5 4-4"/>"#,
    ),
    (
        "thumb",
        r#"<path d="M7.5 11v8.5h-3V11zM7.5 11l3.5-6.5a1.75 1.75 0 0 1 3.2 1.3L13.5 9.5h5a1.75 1.75 0 0 1 1.7 2.1l-1.25 6.25a2 2 0 0 1-2 1.65H7.5"/>"#,
    ),
    (
        "merge",
        r#"<circle cx="6.5" cy="6" r="2.25"/><circle cx="6.5" cy="18" r="2.25"/><circle cx="17.5" cy="12" r="2.25"/><path d="M6.5 8.25v7.5M8 7.75c2 2.75 4.5 4.25 7.25 4.25"/>"#,
    ),
    (
        "progress",
        r#"<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16z"/>"#,
    ),
];

pub fn path(name: &str) -> SharedString {
    format!("kuvert/{name}.svg").into()
}

fn svg(name: &str) -> Option<String> {
    let (_, body) = ICONS.iter().find(|(n, _)| *n == name)?;
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
    ))
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, p: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = p
            .strip_prefix("kuvert/")
            .and_then(|n| n.strip_suffix(".svg"))
        {
            return Ok(svg(name).map(|s| Cow::Owned(s.into_bytes())));
        }
        gpui_kit::assets::AllAssets.load(p)
    }

    fn list(&self, p: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(p)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_source_and_action_icon_exists() {
        use kuvert_core::display::{Button, button_text, source_text};
        use kuvert_core::domain::queue::{ActionKind, Source};
        for s in Source::ALL {
            assert!(
                super::svg(source_text(s).icon).is_some(),
                "{}",
                source_text(s).icon
            );
        }
        let kinds = [
            ActionKind::Approve,
            ActionKind::Merge,
            ActionKind::SendReply,
            ActionKind::React,
            ActionKind::Allow,
            ActionKind::Deny,
            ActionKind::AllowForSession,
            ActionKind::AnswerAgent,
            ActionKind::SendInstruction,
            ActionKind::Rerun,
            ActionKind::MarkDone,
            ActionKind::Archive,
            ActionKind::ArchiveAll,
        ];
        let buttons = kinds
            .into_iter()
            .map(Button::Act)
            .chain([Button::Snooze, Button::Open]);
        for name in buttons
            .filter_map(|b| button_text(b).icon)
            .chain(["undo", "alert"])
        {
            assert!(super::svg(name).is_some(), "{name}");
        }
    }
}
