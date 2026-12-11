//! Buttons and select menus on bot messages, and the interaction a
//! bot's message answers.
//!
//! Custom fork feature, see `developers/` for the human and agent guides.

use std::collections::HashSet;

#[cfg(feature = "validator")]
use validator::Validate;

use super::{Member, User};

/// Most rows on one message
pub const MAX_COMPONENT_ROWS: usize = 5;
/// Most buttons in one row
pub const MAX_ROW_BUTTONS: usize = 5;
/// Most options in one select menu
pub const MAX_SELECT_OPTIONS: usize = 25;

auto_derived!(
    /// Look of a button
    #[derive(Copy, Default)]
    #[serde(rename_all = "snake_case")]
    pub enum ButtonStyle {
        /// Accent colour
        Primary,
        /// Grey
        #[default]
        Secondary,
        /// Green
        Success,
        /// Red
        Danger,
        /// Opens `url`; never sent to the bot
        Link,
    }

    /// A button
    pub struct MessageButton {
        /// Id sent to the bot when clicked (1–100 characters); not set on link buttons
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub id: Option<String>,
        /// Text on the button (up to 80 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub label: Option<String>,
        /// Unicode emoji or custom emoji id shown before the label
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub emoji: Option<String>,
        /// Look of the button
        #[serde(default)]
        pub style: ButtonStyle,
        /// Web address a link button opens (http or https, link buttons only)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub url: Option<String>,
        /// Shown but can't be clicked
        #[serde(skip_serializing_if = "crate::if_false", default)]
        pub disabled: bool,
    }

    /// One choice in a select menu
    pub struct SelectOption {
        /// Text shown (1–100 characters)
        pub label: String,
        /// Value sent to the bot (1–100 characters, unique in the menu)
        pub value: String,
        /// Smaller text under the label (up to 100 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub description: Option<String>,
        /// Unicode emoji or custom emoji id shown before the label
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub emoji: Option<String>,
        /// Selected when the menu is shown
        #[serde(skip_serializing_if = "crate::if_false", default)]
        pub default: bool,
    }

    /// A select menu with fixed choices
    pub struct MessageSelect {
        /// Id sent to the bot when the user picks (1–100 characters)
        pub id: String,
        /// Grey text while nothing is picked (up to 100 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub placeholder: Option<String>,
        /// Choices (1–25)
        pub options: Vec<SelectOption>,
        /// Fewest choices that must be picked (0–25, default 1)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub min: Option<u8>,
        /// Most choices that may be picked (1–25, default 1)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub max: Option<u8>,
        /// Shown but can't be used
        #[serde(skip_serializing_if = "crate::if_false", default)]
        pub disabled: bool,
    }

    /// Something inside a row
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum RowItem {
        Button(MessageButton),
        Select(MessageSelect),
    }

    /// Top level component: a row of up to 5 buttons or one select menu
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum MessageComponent {
        Row {
            /// Buttons (1–5) or a single select menu
            items: Vec<RowItem>,
        },
    }

    /// What kind of interaction a message answers
    #[derive(Copy, Default)]
    #[serde(rename_all = "snake_case")]
    pub enum InteractionKind {
        /// A slash command
        #[default]
        Command,
        /// A button or select menu
        Component,
        /// A submitted form (`name` is the form's title)
        Modal,
    }

    /// The interaction a bot's public reply answers.
    /// Clients show "<user> used /<name>" above the message.
    pub struct MessageInteraction {
        /// Interaction id
        pub id: String,
        /// User who ran the command or clicked
        pub user: String,
        /// Command or component
        #[serde(default)]
        pub kind: InteractionKind,
        /// Command name, or the label of the button / placeholder of the select menu
        pub name: String,
    }

    /// Click a button or pick in a select menu
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataComponentInteract {
        /// Id of the button or select menu
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub component: String,
        /// Picked values (select menus only)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub values: Option<Vec<String>>,
    }

    /// A user clicked a button or picked in a select menu on one of this
    /// bot's messages (delivered only to the bot)
    pub struct ComponentInteraction {
        /// Interaction id; answer with a private reply, a public reply or an
        /// edit of the message. Valid for 15 minutes.
        pub id: String,
        /// Channel the message is in
        pub channel: String,
        /// Server the channel belongs to, if any
        #[serde(skip_serializing_if = "Option::is_none")]
        pub server: Option<String>,
        /// The message the component is on
        pub message: String,
        /// Id of the button or select menu
        pub component: String,
        /// Picked values (select menus only)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub values: Option<Vec<String>>,
        /// User who clicked
        pub user: User,
        /// Member object of that user, if in a server
        #[serde(skip_serializing_if = "Option::is_none")]
        pub member: Option<Member>,
    }

    /// The bot is working on an interaction (delivered only to the user who
    /// started it); clients keep waiting for up to 15 minutes
    pub struct InteractionDeferred {
        /// Interaction id
        pub id: String,
        /// Channel the interaction happened in
        pub channel: String,
    }

    /// Change a private message
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataEditEphemeral {
        /// New content
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub content: Option<String>,
        /// New embeds (no `media`)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        #[cfg_attr(feature = "validator", validate)]
        pub embeds: Option<Vec<super::SendableEmbed>>,
    }

    /// A private message changed (delivered only to the user who sees it)
    pub struct EphemeralMessageUpdate {
        /// Id of the private message
        pub id: String,
        /// Channel it is shown in
        pub channel: String,
        /// New content (absent = no text)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub content: Option<String>,
        /// New embeds (absent = none)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub embeds: Option<Vec<super::Embed>>,
    }
);

impl MessageComponent {
    /// Items of the row
    pub fn items(&self) -> &[RowItem] {
        match self {
            MessageComponent::Row { items } => items,
        }
    }
}

fn len_in(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.chars().count())
}

/// A custom emoji id (26 character ULID) or unicode emoji. Shortcodes like
/// `:smile:` and other plain text are refused: clients would draw them as text.
/// ASCII is only allowed in keycaps (`1️⃣`, `#️⃣`).
pub(crate) fn check_emoji(emoji: &Option<String>, what: &str) -> Result<(), String> {
    let Some(e) = emoji else { return Ok(()) };
    if !len_in(e, 1, 32) {
        return Err(format!("{what}: emoji must be 1–32 characters"));
    }
    let ulid = e.len() == 26 && e.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase());
    if ulid {
        return Ok(());
    }
    let keycap = e.contains('\u{20E3}');
    // Letters (any script, e.g. 「报名」) are text, not emoji; the few letter-like
    // emoji (ℹ️ Ⓜ️) come with the emoji presentation selector U+FE0F
    let presentation = e.contains('\u{FE0F}');
    let bad = e.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || (c.is_ascii() && !(keycap && (c.is_ascii_digit() || c == '#' || c == '*')))
            || (!c.is_ascii() && c.is_alphabetic() && !presentation)
    });
    if bad {
        return Err(format!(
            "{what}: emoji must be a unicode emoji or a custom emoji id"
        ));
    }
    Ok(())
}

/// Check the component rules serde can't express. Returns a human readable error.
pub fn check_components(rows: &[MessageComponent]) -> Result<(), String> {
    if rows.len() > MAX_COMPONENT_ROWS {
        return Err(format!("at most {MAX_COMPONENT_ROWS} rows"));
    }

    let mut ids = HashSet::new();
    let mut take_id = |id: &str, what: &str| -> Result<(), String> {
        if !len_in(id, 1, 100) {
            return Err(format!("{what}: id must be 1–100 characters"));
        }
        if !ids.insert(id.to_string()) {
            return Err(format!("{what}: id `{id}` is used twice"));
        }
        Ok(())
    };

    for (r, row) in rows.iter().enumerate() {
        let items = row.items();
        let selects = items
            .iter()
            .filter(|i| matches!(i, RowItem::Select(_)))
            .count();

        if items.is_empty() {
            return Err(format!("row {r}: empty"));
        }
        if selects > 0 && items.len() > 1 {
            return Err(format!("row {r}: a select menu must be alone in its row"));
        }
        if items.len() > MAX_ROW_BUTTONS {
            return Err(format!("row {r}: at most {MAX_ROW_BUTTONS} buttons"));
        }

        for (i, item) in items.iter().enumerate() {
            let what = format!("row {r} item {i}");
            match item {
                RowItem::Button(b) => {
                    if b.label.as_deref().is_none_or(str::is_empty) && b.emoji.is_none() {
                        return Err(format!("{what}: a button needs a label or an emoji"));
                    }
                    if b.label.as_deref().is_some_and(|l| !len_in(l, 0, 80)) {
                        return Err(format!("{what}: label must be at most 80 characters"));
                    }
                    check_emoji(&b.emoji, &what)?;

                    if matches!(b.style, ButtonStyle::Link) {
                        let Some(url) = &b.url else {
                            return Err(format!("{what}: a link button needs a url"));
                        };
                        if b.id.is_some() {
                            return Err(format!("{what}: a link button has no id"));
                        }
                        if !len_in(url, 1, 512)
                            || !(url.starts_with("https://") || url.starts_with("http://"))
                        {
                            return Err(format!(
                                "{what}: url must be http(s) and at most 512 characters"
                            ));
                        }
                    } else {
                        if b.url.is_some() {
                            return Err(format!("{what}: only link buttons have a url"));
                        }
                        let Some(id) = &b.id else {
                            return Err(format!("{what}: a button needs an id"));
                        };
                        take_id(id, &what)?;
                    }
                }
                RowItem::Select(s) => {
                    take_id(&s.id, &what)?;
                    if s.placeholder.as_deref().is_some_and(|p| !len_in(p, 0, 100)) {
                        return Err(format!("{what}: placeholder must be at most 100 characters"));
                    }
                    if s.options.is_empty() || s.options.len() > MAX_SELECT_OPTIONS {
                        return Err(format!("{what}: 1–{MAX_SELECT_OPTIONS} options"));
                    }

                    let mut values = HashSet::new();
                    for o in &s.options {
                        if !len_in(&o.label, 1, 100) || !len_in(&o.value, 1, 100) {
                            return Err(format!(
                                "{what}: option label and value must be 1–100 characters"
                            ));
                        }
                        if o.description.as_deref().is_some_and(|d| !len_in(d, 0, 100)) {
                            return Err(format!(
                                "{what}: option description must be at most 100 characters"
                            ));
                        }
                        check_emoji(&o.emoji, &what)?;
                        if !values.insert(o.value.as_str()) {
                            return Err(format!("{what}: option value `{}` is used twice", o.value));
                        }
                    }

                    let (min, max) = s.range();
                    if min > max || max == 0 || max > s.options.len() {
                        return Err(format!(
                            "{what}: need 0 ≤ min ≤ max ≤ number of options and max ≥ 1"
                        ));
                    }
                    if s.options.iter().filter(|o| o.default).count() > max {
                        return Err(format!("{what}: more default options than max"));
                    }
                }
            }
        }
    }

    Ok(())
}

impl MessageSelect {
    /// (min, max) picks, with defaults filled in
    pub fn range(&self) -> (usize, usize) {
        (
            self.min.map(usize::from).unwrap_or(1),
            self.max.map(usize::from).unwrap_or(1),
        )
    }
}

/// Find a clickable component by id; `None` for unknown ids and link buttons
pub fn find_component<'a>(rows: &'a [MessageComponent], id: &str) -> Option<&'a RowItem> {
    rows.iter().flat_map(|r| r.items()).find(|item| match item {
        RowItem::Button(b) => b.id.as_deref() == Some(id),
        RowItem::Select(s) => s.id == id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(v: serde_json::Value) -> Vec<MessageComponent> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn accepts_buttons_and_select() {
        let r = rows(serde_json::json!([
            { "type": "row", "items": [
                { "type": "button", "id": "yes", "label": "好", "style": "success" },
                { "type": "button", "id": "no", "emoji": "❌" },
                { "type": "button", "label": "文档", "style": "link", "url": "https://example.com" }
            ] },
            { "type": "row", "items": [
                { "type": "select", "id": "pick", "options": [
                    { "label": "A", "value": "a" }, { "label": "B", "value": "b", "default": true }
                ], "max": 2 }
            ] }
        ]));
        assert_eq!(check_components(&r), Ok(()));
        assert!(find_component(&r, "pick").is_some());
        assert!(find_component(&r, "yes").is_some());
        assert!(find_component(&r, "nope").is_none());
    }

    #[test]
    fn rejects_bad_shapes() {
        for bad in [
            serde_json::json!([{ "type": "row", "items": [] }]),
            serde_json::json!([{ "type": "row", "items": [
                { "type": "button", "id": "a", "label": "a" }, { "type": "button", "id": "a", "label": "b" }
            ] }]),
            serde_json::json!([{ "type": "row", "items": [{ "type": "button", "label": "x" }] }]),
            serde_json::json!([{ "type": "row", "items": [{ "type": "button", "id": "x" }] }]),
            serde_json::json!([{ "type": "row", "items": [
                { "type": "button", "id": "x", "label": "l", "style": "link", "url": "https://a" }
            ] }]),
            serde_json::json!([{ "type": "row", "items": [
                { "type": "button", "label": "l", "style": "link", "url": "javascript:alert(1)" }
            ] }]),
            serde_json::json!([{ "type": "row", "items": [
                { "type": "select", "id": "s", "options": [{ "label": "A", "value": "a" }] },
                { "type": "button", "id": "b", "label": "b" }
            ] }]),
            serde_json::json!([{ "type": "row", "items": [
                { "type": "select", "id": "s", "options": [{ "label": "A", "value": "a" }], "max": 2 }
            ] }]),
            serde_json::json!([{ "type": "row", "items": [
                { "type": "select", "id": "s", "options": [] }
            ] }]),
        ] {
            assert!(check_components(&rows(bad.clone())).is_err(), "{bad}");
        }

        let six: Vec<_> = (0..6)
            .map(|i| serde_json::json!({ "type": "button", "id": format!("b{i}"), "label": "x" }))
            .collect();
        assert!(check_components(&rows(serde_json::json!([{ "type": "row", "items": six }]))).is_err());
    }

    #[test]
    fn emoji_must_look_like_emoji() {
        let button = |e: &str| rows(serde_json::json!([{ "type": "row", "items": [
            { "type": "button", "id": "b", "label": "x", "emoji": e }
        ] }]));
        let option = |e: &str| rows(serde_json::json!([{ "type": "row", "items": [
            { "type": "select", "id": "s", "options": [{ "label": "A", "value": "a", "emoji": e }] }
        ] }]));
        for good in ["❌", "👍🏽", "🇨🇳", "1️⃣", "#️⃣", "👨‍👩‍👧", "ℹ️", "Ⓜ️", "🀄", "㊗️", "01HQ7Z8Y9X0W1V2T3S4R5Q6P7N"] {
            assert_eq!(check_components(&button(good)), Ok(()), "{good}");
            assert_eq!(check_components(&option(good)), Ok(()), "{good}");
        }
        for bad in [":smile:", "smile", "thumbs-up", "👍 👍", "1", "01hq7z8y9x0w1v2t3s4r5q6p7n", "\n", "报名", "笑", "ありがとう", "é"] {
            assert!(check_components(&button(bad)).is_err(), "{bad}");
            assert!(check_components(&option(bad)).is_err(), "{bad}");
        }
    }
}
