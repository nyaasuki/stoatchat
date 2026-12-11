//! Pop-up forms ("modals") bots open in answer to a slash command or a
//! button / select menu click.
//!
//! Custom fork feature, see `developers/` for the human and agent guides.

use std::collections::HashSet;

#[cfg(feature = "validator")]
use validator::Validate;

use super::{Member, SelectOption, User, MAX_SELECT_OPTIONS};

/// Most fields in one form
pub const MAX_MODAL_FIELDS: usize = 5;
/// Longest text a text field may take
pub const MAX_MODAL_TEXT: usize = 4000;

#[allow(dead_code)]
fn yes() -> bool {
    true
}

#[allow(dead_code)]
fn is_true(b: &bool) -> bool {
    *b
}

auto_derived!(
    /// Size of a text field
    #[derive(Copy, Default)]
    #[serde(rename_all = "snake_case")]
    pub enum TextFieldStyle {
        /// One line
        #[default]
        Short,
        /// Several lines
        Paragraph,
    }

    /// A text field in a form
    pub struct ModalTextField {
        /// Id sent back to the bot (1–100 characters, unique in the form)
        pub id: String,
        /// Label above the field (1–45 characters)
        pub label: String,
        /// Smaller text under the label (up to 100 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub description: Option<String>,
        /// One line or several
        #[serde(default)]
        pub style: TextFieldStyle,
        /// Grey text while empty (up to 100 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub placeholder: Option<String>,
        /// Text already filled in (up to `max_length`)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub value: Option<String>,
        /// Fewest characters (0–4000, default 0); only checked when something is typed
        /// or the field is required
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub min_length: Option<u16>,
        /// Most characters (1–4000, default 4000)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub max_length: Option<u16>,
        /// Must be filled in (default true)
        #[serde(skip_serializing_if = "is_true", default = "yes")]
        pub required: bool,
    }

    /// A select menu in a form
    pub struct ModalSelectField {
        /// Id sent back to the bot (1–100 characters, unique in the form)
        pub id: String,
        /// Label above the menu (1–45 characters)
        pub label: String,
        /// Smaller text under the label (up to 100 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub description: Option<String>,
        /// Grey text while nothing is picked (up to 100 characters)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub placeholder: Option<String>,
        /// Choices (1–25)
        pub options: Vec<SelectOption>,
        /// Fewest picks (0–25, default 1; 0 makes it optional)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub min: Option<u8>,
        /// Most picks (1–25, default 1)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub max: Option<u8>,
    }

    /// A field in a form
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum ModalField {
        Text(ModalTextField),
        Select(ModalSelectField),
    }

    /// Open a form for the user who started an interaction
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataOpenModal {
        /// Id sent back to the bot with the answers (1–100 characters)
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub id: String,
        /// Title of the form (1–45 characters)
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 45)))]
        pub title: String,
        /// Fields (1–5)
        pub fields: Vec<ModalField>,
    }

    /// Result of opening a form
    pub struct ModalOpenResponse {
        /// Form id
        pub id: String,
    }

    /// A bot opened a form (delivered only to the user who started the interaction)
    pub struct ModalOpen {
        /// Form id; submit with `POST /channels/{channel}/modals/{id}`.
        /// Valid for 15 minutes.
        pub id: String,
        /// Interaction the form answers
        pub interaction: String,
        /// Channel
        pub channel: String,
        /// Bot that opened it
        pub bot: String,
        /// Title
        pub title: String,
        /// Fields
        pub fields: Vec<ModalField>,
    }

    /// The answer to one field
    pub struct ModalFieldValue {
        /// Field id
        pub id: String,
        /// Text typed (text fields; empty when left blank)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub value: Option<String>,
        /// Values picked (select menus; may be empty when optional)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub values: Option<Vec<String>>,
    }

    /// Submit a form
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataSubmitModal {
        /// Answers; fields left out count as blank
        #[serde(default)]
        pub fields: Vec<ModalFieldValue>,
    }

    /// A user submitted a form one of this bot's interactions opened
    /// (delivered only to the bot)
    pub struct ModalSubmission {
        /// New interaction id; answer it like any other (private reply,
        /// public reply, defer). Valid for 15 minutes. It can't open another form.
        pub id: String,
        /// The form's id as the bot gave it
        pub modal: String,
        /// Interaction that opened the form
        pub interaction: String,
        /// Answers for every field, in the form's order (blank text fields
        /// have an empty `value`, unpicked menus an empty `values`)
        pub fields: Vec<ModalFieldValue>,
        /// Channel
        pub channel: String,
        /// Server the channel belongs to, if any
        #[serde(skip_serializing_if = "Option::is_none")]
        pub server: Option<String>,
        /// Message whose button / select menu opened the form, if any
        #[serde(skip_serializing_if = "Option::is_none")]
        pub message: Option<String>,
        /// User who submitted
        pub user: User,
        /// Member object of that user, if in a server
        #[serde(skip_serializing_if = "Option::is_none")]
        pub member: Option<Member>,
    }
);

fn len_in(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.chars().count())
}

impl ModalField {
    /// Field id
    pub fn id(&self) -> &str {
        match self {
            ModalField::Text(f) => &f.id,
            ModalField::Select(f) => &f.id,
        }
    }
}

impl ModalTextField {
    /// (min, max) length, with defaults filled in
    pub fn range(&self) -> (usize, usize) {
        (
            self.min_length.map(usize::from).unwrap_or(0),
            self.max_length.map(usize::from).unwrap_or(MAX_MODAL_TEXT),
        )
    }
}

impl ModalSelectField {
    /// (min, max) picks, with defaults filled in
    pub fn range(&self) -> (usize, usize) {
        (
            self.min.map(usize::from).unwrap_or(1),
            self.max.map(usize::from).unwrap_or(1),
        )
    }
}

impl DataOpenModal {
    /// Check the rules serde can't express. Returns a human readable error.
    pub fn check(&self) -> Result<(), String> {
        if !len_in(&self.id, 1, 100) {
            return Err("id must be 1–100 characters".into());
        }
        if !len_in(&self.title, 1, 45) {
            return Err("title must be 1–45 characters".into());
        }
        if self.fields.is_empty() || self.fields.len() > MAX_MODAL_FIELDS {
            return Err(format!("1–{MAX_MODAL_FIELDS} fields"));
        }

        let mut ids = HashSet::new();
        for (i, field) in self.fields.iter().enumerate() {
            let what = format!("field {i}");
            if !len_in(field.id(), 1, 100) {
                return Err(format!("{what}: id must be 1–100 characters"));
            }
            if !ids.insert(field.id()) {
                return Err(format!("{what}: id `{}` is used twice", field.id()));
            }

            let (label, description, placeholder) = match field {
                ModalField::Text(f) => (&f.label, &f.description, &f.placeholder),
                ModalField::Select(f) => (&f.label, &f.description, &f.placeholder),
            };
            if !len_in(label, 1, 45) {
                return Err(format!("{what}: label must be 1–45 characters"));
            }
            if description.as_deref().is_some_and(|d| !len_in(d, 0, 100)) {
                return Err(format!("{what}: description must be at most 100 characters"));
            }
            if placeholder.as_deref().is_some_and(|p| !len_in(p, 0, 100)) {
                return Err(format!("{what}: placeholder must be at most 100 characters"));
            }

            match field {
                ModalField::Text(f) => {
                    let (min, max) = f.range();
                    if min > max || max == 0 || max > MAX_MODAL_TEXT {
                        return Err(format!(
                            "{what}: need 0 ≤ min_length ≤ max_length ≤ {MAX_MODAL_TEXT} and max_length ≥ 1"
                        ));
                    }
                    if f.value.as_deref().is_some_and(|v| !len_in(v, 0, max)) {
                        return Err(format!("{what}: value is longer than max_length"));
                    }
                }
                ModalField::Select(f) => {
                    if f.options.is_empty() || f.options.len() > MAX_SELECT_OPTIONS {
                        return Err(format!("{what}: 1–{MAX_SELECT_OPTIONS} options"));
                    }

                    let mut values = HashSet::new();
                    for o in &f.options {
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
                        super::check_emoji(&o.emoji, &what)?;
                        if !values.insert(o.value.as_str()) {
                            return Err(format!(
                                "{what}: option value `{}` is used twice",
                                o.value
                            ));
                        }
                    }

                    let (min, max) = f.range();
                    if min > max || max == 0 || max > f.options.len() {
                        return Err(format!(
                            "{what}: need 0 ≤ min ≤ max ≤ number of options and max ≥ 1"
                        ));
                    }
                    if f.options.iter().filter(|o| o.default).count() > max {
                        return Err(format!("{what}: more default options than max"));
                    }
                }
            }
        }

        Ok(())
    }
}

/// Check a user's answers against the form. Returns the answers for every
/// field in the form's order, or a human readable error.
pub fn check_modal_answers(
    fields: &[ModalField],
    given: &[ModalFieldValue],
) -> Result<Vec<ModalFieldValue>, String> {
    let mut seen = HashSet::new();
    for answer in given {
        if !fields.iter().any(|f| f.id() == answer.id) {
            return Err(format!("unknown field `{}`", answer.id));
        }
        if !seen.insert(answer.id.as_str()) {
            return Err(format!("field `{}` given twice", answer.id));
        }
    }

    let mut result = Vec::with_capacity(fields.len());
    for field in fields {
        let answer = given.iter().find(|a| a.id == field.id());
        match field {
            ModalField::Text(f) => {
                if answer.is_some_and(|a| a.values.is_some()) {
                    return Err(format!("field `{}` takes text", f.id));
                }
                let text = answer
                    .and_then(|a| a.value.clone())
                    .unwrap_or_default();
                let trimmed_empty = text.trim().is_empty();
                let (min, max) = f.range();
                if f.required && trimmed_empty {
                    return Err(format!("field `{}` is required", f.id));
                }
                // An optional field left blank skips the length check
                if !(trimmed_empty && !f.required) && !len_in(&text, min, max) {
                    return Err(format!("field `{}` must be {min}–{max} characters", f.id));
                }
                result.push(ModalFieldValue {
                    id: f.id.clone(),
                    value: Some(if trimmed_empty { String::new() } else { text }),
                    values: None,
                });
            }
            ModalField::Select(f) => {
                if answer.is_some_and(|a| a.value.is_some()) {
                    return Err(format!("field `{}` takes picks", f.id));
                }
                let values = answer
                    .and_then(|a| a.values.clone())
                    .unwrap_or_default();
                let (min, max) = f.range();
                let unique: HashSet<&str> = values.iter().map(String::as_str).collect();
                if values.len() < min
                    || values.len() > max
                    || unique.len() != values.len()
                    || !values
                        .iter()
                        .all(|v| f.options.iter().any(|o| &o.value == v))
                {
                    return Err(format!("field `{}`: picks don't match the menu", f.id));
                }
                result.push(ModalFieldValue {
                    id: f.id.clone(),
                    value: None,
                    values: Some(values),
                });
            }
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modal(v: serde_json::Value) -> DataOpenModal {
        serde_json::from_value(v).unwrap()
    }

    fn sample() -> DataOpenModal {
        modal(serde_json::json!({
            "id": "signup",
            "title": "报名",
            "fields": [
                { "type": "text", "id": "name", "label": "名字", "max_length": 20 },
                { "type": "text", "id": "note", "label": "备注", "style": "paragraph", "required": false, "min_length": 5 },
                { "type": "select", "id": "day", "label": "哪天", "max": 2, "options": [
                    { "label": "周六", "value": "sat" }, { "label": "周日", "value": "sun" }
                ] }
            ]
        }))
    }

    fn answer(id: &str, value: Option<&str>, values: Option<Vec<&str>>) -> ModalFieldValue {
        ModalFieldValue {
            id: id.into(),
            value: value.map(Into::into),
            values: values.map(|v| v.into_iter().map(Into::into).collect()),
        }
    }

    #[test]
    fn defaults_and_shape() {
        let m = sample();
        assert!(m.check().is_ok());
        let ModalField::Text(name) = &m.fields[0] else {
            panic!()
        };
        assert!(name.required, "required defaults to true");
        assert_eq!(name.style, TextFieldStyle::Short);
        // required: true is not written back out
        let json = serde_json::to_value(&m.fields[0]).unwrap();
        assert!(json.get("required").is_none());
        let json = serde_json::to_value(&m.fields[1]).unwrap();
        assert_eq!(json["required"], false);
    }

    #[test]
    fn rejects_bad_forms() {
        let mut m = sample();
        m.fields.clear();
        assert!(m.check().is_err(), "no fields");

        let mut m = sample();
        let extra = m.fields[0].clone();
        m.fields.extend([extra.clone(), extra.clone(), extra]);
        assert!(m.check().is_err(), "duplicate ids");

        let mut m = sample();
        m.title = "x".repeat(46);
        assert!(m.check().is_err(), "long title");

        let mut m = sample();
        if let ModalField::Text(f) = &mut m.fields[0] {
            f.value = Some("x".repeat(21));
        }
        assert!(m.check().is_err(), "prefill longer than max");

        let mut m = sample();
        if let ModalField::Text(f) = &mut m.fields[0] {
            f.min_length = Some(30);
        }
        assert!(m.check().is_err(), "min > max");

        let mut m = sample();
        if let ModalField::Select(f) = &mut m.fields[2] {
            f.max = Some(3);
        }
        assert!(m.check().is_err(), "max > options");

        let mut m = sample();
        if let ModalField::Select(f) = &mut m.fields[2] {
            f.options[0].emoji = Some("报名".into());
        }
        assert!(m.check().is_err(), "text as emoji");
    }

    #[test]
    fn answers() {
        let fields = sample().fields;

        let ok = check_modal_answers(
            &fields,
            &[
                answer("name", Some("岛风"), None),
                answer("day", None, Some(vec!["sun", "sat"])),
            ],
        )
        .unwrap();
        assert_eq!(ok.len(), 3);
        assert_eq!(ok[1].value.as_deref(), Some(""), "blank optional field");
        assert_eq!(ok[2].values.as_ref().unwrap().len(), 2);

        // Required text missing or only spaces
        assert!(check_modal_answers(&fields, &[answer("day", None, Some(vec!["sat"]))]).is_err());
        assert!(check_modal_answers(
            &fields,
            &[answer("name", Some("  "), None), answer("day", None, Some(vec!["sat"]))]
        )
        .is_err());

        // Optional text too short when something is typed
        assert!(check_modal_answers(
            &fields,
            &[
                answer("name", Some("a"), None),
                answer("note", Some("abc"), None),
                answer("day", None, Some(vec!["sat"]))
            ]
        )
        .is_err());

        // Too long
        assert!(check_modal_answers(
            &fields,
            &[
                answer("name", Some(&"x".repeat(21)), None),
                answer("day", None, Some(vec!["sat"]))
            ]
        )
        .is_err());

        // Unknown pick, duplicate pick, unknown field, wrong shape
        for bad in [
            vec![answer("name", Some("a"), None), answer("day", None, Some(vec!["mon"]))],
            vec![answer("name", Some("a"), None), answer("day", None, Some(vec!["sat", "sat"]))],
            vec![answer("name", Some("a"), None), answer("day", None, Some(vec![]))],
            vec![
                answer("name", Some("a"), None),
                answer("day", None, Some(vec!["sat"])),
                answer("x", Some("a"), None),
            ],
            vec![answer("name", None, Some(vec!["a"])), answer("day", None, Some(vec!["sat"]))],
            vec![
                answer("name", Some("a"), None),
                answer("name", Some("b"), None),
                answer("day", None, Some(vec!["sat"])),
            ],
        ] {
            assert!(check_modal_answers(&fields, &bad).is_err(), "{bad:?}");
        }
    }
}
