//! Slash commands registered by bots, command invocations and
//! private ("only you can see this") replies.
//!
//! Custom fork feature, see `developers/` for the human and agent guides.

#[cfg(feature = "validator")]
use validator::Validate;

use super::{Member, Message, SendableEmbed, User};

/// Most commands a single bot may register
pub const MAX_BOT_COMMANDS: usize = 50;
/// Most options a single command may declare
pub const MAX_COMMAND_OPTIONS: usize = 10;
/// Most choices a single option may declare
pub const MAX_COMMAND_CHOICES: usize = 25;
/// Highest permission bit field a command may require (bits 0–51)
pub const MAX_PERMISSION_BITS: i64 = 0x000F_FFFF_FFFF_FFFF;

auto_derived!(
    /// Type of a command option
    #[derive(Copy)]
    #[serde(rename_all = "snake_case")]
    pub enum CommandOptionType {
        /// Free text
        String,
        /// Whole number (64-bit signed)
        Integer,
        /// true / false
        Boolean,
        /// A user id; must be a member of the server (or a recipient in a DM / group)
        User,
        /// A channel id; must be in the same server
        Channel,
        /// A role id; must exist in the same server
        Role,
    }

    /// Value of a command option
    #[serde(untagged)]
    pub enum CommandValue {
        Boolean(bool),
        Integer(i64),
        String(String),
    }

    /// A preset value the user can pick for an option
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct CommandChoice {
        /// Text shown in the picker
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub name: String,
        /// Value sent to the bot
        pub value: CommandValue,
    }

    /// An option (argument) a command takes
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct CommandOption {
        /// Option name, 1–32 lowercase letters, digits, `_` or `-` (any script)
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub name: String,
        /// Short description shown in the picker
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub description: String,
        /// Value type
        #[serde(rename = "type")]
        pub option_type: CommandOptionType,
        /// Whether the option must be given
        #[serde(skip_serializing_if = "crate::if_false", default)]
        pub required: bool,
        /// If set, the value must be one of these
        #[serde(skip_serializing_if = "Vec::is_empty", default)]
        #[cfg_attr(feature = "validator", validate)]
        pub choices: Vec<CommandChoice>,
        /// Ask the bot for suggestions while the user types this option
        /// (string and integer options only, not together with `choices`).
        /// The bot gets `CommandAutocomplete` and answers with
        /// `POST /channels/{id}/autocomplete/{autocomplete_id}` within 3 seconds.
        #[serde(skip_serializing_if = "crate::if_false", default)]
        pub autocomplete: bool,
    }

    /// A slash command registered by a bot
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct BotCommand {
        /// Command name without the leading `/`,
        /// 1–32 lowercase letters, digits, `_` or `-` (any script)
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub name: String,
        /// Short description shown in the picker
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub description: String,
        /// Options the command takes; required options must come first
        #[serde(skip_serializing_if = "Vec::is_empty", default)]
        #[cfg_attr(feature = "validator", validate)]
        pub options: Vec<CommandOption>,
        /// Channel permissions (bit field) the invoking user must have
        /// in the channel; commands are hidden from users lacking them
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub permissions: Option<i64>,
    }

    /// Replace a bot's command list
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataSetBotCommands {
        /// The full new command list; an empty list removes all commands
        #[cfg_attr(feature = "validator", validate)]
        pub commands: Vec<BotCommand>,
    }

    /// Commands one bot offers in a channel
    pub struct ChannelBotCommands {
        /// Bot id (equal to its user id)
        pub bot: String,
        /// Commands this user may run here
        pub commands: Vec<BotCommand>,
    }

    /// A named option value
    pub struct CommandOptionValue {
        /// Option name
        pub name: String,
        /// Value
        pub value: CommandValue,
    }

    /// Run a bot's command in a channel
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataInvokeCommand {
        /// Id of the bot whose command to run
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 128)))]
        pub bot: String,
        /// Command name without the leading `/`
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub command: String,
        /// Option values
        #[serde(default)]
        pub options: Vec<CommandOptionValue>,
    }

    /// Result of running a command
    pub struct CommandInvokeResponse {
        /// Interaction id; private replies to this run carry it
        pub id: String,
    }

    /// Command invocation as delivered to the bot
    pub struct CommandInvocation {
        /// Interaction id; pass it to the private reply route.
        /// Valid for 15 minutes.
        pub id: String,
        /// Command name
        pub command: String,
        /// Validated option values, in the order the user gave them
        pub options: Vec<CommandOptionValue>,
        /// Channel the command was run in
        pub channel: String,
        /// Server the channel belongs to, if any
        #[serde(skip_serializing_if = "Option::is_none")]
        pub server: Option<String>,
        /// User who ran the command
        pub user: User,
        /// Member object of that user, if in a server
        #[serde(skip_serializing_if = "Option::is_none")]
        pub member: Option<Member>,
    }

    /// Ask a bot for suggestions for the option the user is typing
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataCommandAutocomplete {
        /// Id of the bot whose command it is
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 128)))]
        pub bot: String,
        /// Command name without the leading `/`
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub command: String,
        /// Name of the option being typed (must have `autocomplete`)
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub focused: String,
        /// What the user has typed so far for it (may be empty)
        #[cfg_attr(feature = "validator", validate(length(max = 100)))]
        #[serde(default)]
        pub value: String,
        /// Other options already filled in; only their names and types are checked
        #[serde(default)]
        pub options: Vec<CommandOptionValue>,
    }

    /// Request for suggestions, as delivered to the bot
    pub struct CommandAutocomplete {
        /// Autocomplete id; answer with
        /// `POST /channels/{channel}/autocomplete/{id}` within 3 seconds
        pub id: String,
        /// Command name
        pub command: String,
        /// Name of the option being typed
        pub focused: String,
        /// What the user has typed so far for it
        pub value: String,
        /// Other options already filled in (not validated beyond name and type)
        pub options: Vec<CommandOptionValue>,
        /// Channel the user is typing in
        pub channel: String,
        /// Server the channel belongs to, if any
        #[serde(skip_serializing_if = "Option::is_none")]
        pub server: Option<String>,
        /// Id of the user who is typing
        pub user: String,
    }

    /// A bot's suggestions
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataAutocompleteChoices {
        /// Up to 25 suggestions; values must match the option's type
        #[cfg_attr(feature = "validator", validate)]
        pub choices: Vec<CommandChoice>,
    }

    /// A bot's suggestions, as delivered to the user who asked
    pub struct AutocompleteResult {
        /// Autocomplete id returned when asking
        pub id: String,
        /// Channel
        pub channel: String,
        /// Suggestions (may be empty)
        pub choices: Vec<CommandChoice>,
    }

    /// Private message only one user can see
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataEphemeralMessage {
        /// User who will see the message.
        /// May be left out when `interaction` is given (defaults to the user who ran it).
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub user: Option<String>,
        /// Interaction id this message answers
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub interaction: Option<String>,
        /// Message content
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub content: Option<String>,
        /// Embeds (no `media`). Masquerade is not allowed: private
        /// messages always show the bot's real name and avatar.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        #[cfg_attr(feature = "validator", validate)]
        pub embeds: Option<Vec<SendableEmbed>>,
    }

    /// Private message as delivered to the client
    pub struct EphemeralMessage {
        /// The message; it is never stored and cannot be fetched, edited,
        /// replied to or reacted to
        pub message: Message,
        /// Interaction this answers, if any
        #[serde(skip_serializing_if = "Option::is_none")]
        pub interaction: Option<String>,
        /// Name of the command this answers, if any (for a click: the
        /// button's label or the select menu's placeholder)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub command: Option<String>,
        /// Whether `command` is a slash command or a button / select menu
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub kind: Option<super::InteractionKind>,
    }
);

/// Whether `name` is a valid command or option name:
/// 1–32 characters, letters / digits (any script, no ASCII upper case), `_` or `-`
pub fn is_valid_command_name(name: &str) -> bool {
    let count = name.chars().count();
    (1..=32).contains(&count)
        && name
            .chars()
            .all(|c| (c.is_alphanumeric() && !c.is_uppercase()) || c == '_' || c == '-')
}

impl CommandOptionType {
    /// Whether a value has the right shape for this type
    pub fn accepts(&self, value: &CommandValue) -> bool {
        matches!(
            (self, value),
            (CommandOptionType::Boolean, CommandValue::Boolean(_))
                | (CommandOptionType::Integer, CommandValue::Integer(_))
                | (
                    CommandOptionType::String
                        | CommandOptionType::User
                        | CommandOptionType::Channel
                        | CommandOptionType::Role,
                    CommandValue::String(_)
                )
        )
    }
}

impl BotCommand {
    /// Check rules the derive validator can't express.
    /// Returns a human readable error.
    pub fn check(&self) -> Result<(), String> {
        if !is_valid_command_name(&self.name) {
            return Err(format!("invalid command name `{}`", self.name));
        }

        if self.options.len() > MAX_COMMAND_OPTIONS {
            return Err(format!(
                "`{}` has more than {MAX_COMMAND_OPTIONS} options",
                self.name
            ));
        }

        if let Some(bits) = self.permissions {
            if !(0..=MAX_PERMISSION_BITS).contains(&bits) {
                return Err(format!("`{}`: invalid permissions", self.name));
            }
        }

        let mut seen_optional = false;
        for (i, option) in self.options.iter().enumerate() {
            if !is_valid_command_name(&option.name) {
                return Err(format!(
                    "`{}`: invalid option name `{}`",
                    self.name, option.name
                ));
            }

            if self.options[..i].iter().any(|o| o.name == option.name) {
                return Err(format!(
                    "`{}`: duplicate option `{}`",
                    self.name, option.name
                ));
            }

            if option.required && seen_optional {
                return Err(format!(
                    "`{}`: required option `{}` must come before optional ones",
                    self.name, option.name
                ));
            }
            seen_optional |= !option.required;

            if option.choices.len() > MAX_COMMAND_CHOICES {
                return Err(format!(
                    "`{}`: option `{}` has more than {MAX_COMMAND_CHOICES} choices",
                    self.name, option.name
                ));
            }

            if !option.choices.is_empty()
                && !matches!(
                    option.option_type,
                    CommandOptionType::String | CommandOptionType::Integer
                )
            {
                return Err(format!(
                    "`{}`: only string and integer options can have choices",
                    self.name
                ));
            }

            if option.autocomplete {
                if !option.choices.is_empty() {
                    return Err(format!(
                        "`{}`: option `{}` can't have both choices and autocomplete",
                        self.name, option.name
                    ));
                }
                if !matches!(
                    option.option_type,
                    CommandOptionType::String | CommandOptionType::Integer
                ) {
                    return Err(format!(
                        "`{}`: only string and integer options can autocomplete",
                        self.name
                    ));
                }
            }

            check_choices(&option.choices, option.option_type).map_err(|error| {
                format!("`{}`: option `{}`: {error}", self.name, option.name)
            })?;
        }

        Ok(())
    }
}

/// Check choices (fixed ones, or a bot's autocomplete suggestions) against
/// the option type: at most 25, string values up to 100 characters, values unique
pub fn check_choices(choices: &[CommandChoice], option_type: CommandOptionType) -> Result<(), String> {
    if choices.len() > MAX_COMMAND_CHOICES {
        return Err(format!("more than {MAX_COMMAND_CHOICES} choices"));
    }

    for (j, choice) in choices.iter().enumerate() {
        let name_len = choice.name.chars().count();
        if !(1..=100).contains(&name_len) {
            return Err("choice names must be 1–100 characters".to_string());
        }

        if let CommandValue::String(value) = &choice.value {
            if value.chars().count() > 100 {
                return Err(format!(
                    "choice `{}` is longer than 100 characters",
                    choice.name
                ));
            }
        }

        if choices[..j].iter().any(|c| c.value == choice.value) {
            return Err("the same choice value twice".to_string());
        }

        if !option_type.accepts(&choice.value) {
            return Err(format!("choice `{}` has the wrong type", choice.name));
        }
    }

    Ok(())
}

/// Check a whole command list (names unique, count, each command)
pub fn check_bot_commands(commands: &[BotCommand]) -> Result<(), String> {
    if commands.len() > MAX_BOT_COMMANDS {
        return Err(format!("more than {MAX_BOT_COMMANDS} commands"));
    }

    for (i, command) in commands.iter().enumerate() {
        command.check()?;
        if commands[..i].iter().any(|c| c.name == command.name) {
            return Err(format!("duplicate command `{}`", command.name));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(name: &str, t: CommandOptionType, required: bool) -> CommandOption {
        CommandOption {
            name: name.into(),
            description: "d".into(),
            option_type: t,
            required,
            choices: vec![],
            autocomplete: false,
        }
    }

    #[test]
    fn names() {
        assert!(is_valid_command_name("ping"));
        assert!(is_valid_command_name("私密频道"));
        assert!(is_valid_command_name("add_user-2"));
        assert!(!is_valid_command_name("Ping"));
        assert!(!is_valid_command_name("has space"));
        assert!(!is_valid_command_name(""));
        assert!(!is_valid_command_name(&"a".repeat(33)));
    }

    #[test]
    fn command_rules() {
        let mut cmd = BotCommand {
            name: "open".into(),
            description: "d".into(),
            options: vec![
                opt("who", CommandOptionType::User, true),
                opt("minutes", CommandOptionType::Integer, false),
            ],
            permissions: None,
        };
        assert!(cmd.check().is_ok());

        cmd.options.push(opt("late", CommandOptionType::String, true));
        assert!(cmd.check().is_err(), "required after optional");

        cmd.options.pop();
        cmd.options.push(opt("who", CommandOptionType::String, false));
        assert!(cmd.check().is_err(), "duplicate option");

        cmd.options.pop();
        cmd.options[1].choices.push(CommandChoice {
            name: "x".into(),
            value: CommandValue::String("x".into()),
        });
        assert!(cmd.check().is_err(), "choice type mismatch");

        cmd.options[1].choices[0].value = CommandValue::Integer(30);
        assert!(cmd.check().is_ok());

        assert!(check_bot_commands(&[cmd.clone(), cmd.clone()]).is_err(), "duplicate command");

        cmd.options[1].autocomplete = true;
        assert!(cmd.check().is_err(), "choices and autocomplete");

        cmd.options[1].choices.clear();
        assert!(cmd.check().is_ok());

        cmd.options[0].autocomplete = true;
        assert!(cmd.check().is_err(), "user options can't autocomplete");
    }

    #[test]
    fn autocomplete_choices() {
        let choice = |name: &str, value: CommandValue| CommandChoice {
            name: name.into(),
            value,
        };
        let ok = vec![
            choice("一", CommandValue::String("1".into())),
            choice("二", CommandValue::String("2".into())),
        ];
        assert!(check_choices(&ok, CommandOptionType::String).is_ok());
        assert!(check_choices(&ok, CommandOptionType::Integer).is_err());
        assert!(check_choices(&[], CommandOptionType::String).is_ok());

        let dup = vec![ok[0].clone(), ok[0].clone()];
        assert!(check_choices(&dup, CommandOptionType::String).is_err());

        let many: Vec<_> = (0..26)
            .map(|i| choice("x", CommandValue::Integer(i)))
            .collect();
        assert!(check_choices(&many, CommandOptionType::Integer).is_err());
        assert!(check_choices(&many[..25], CommandOptionType::Integer).is_ok());

        let long = vec![choice("x", CommandValue::String("a".repeat(101)))];
        assert!(check_choices(&long, CommandOptionType::String).is_err());
        let empty_name = vec![choice("", CommandValue::Integer(1))];
        assert!(check_choices(&empty_name, CommandOptionType::Integer).is_err());
    }

    #[test]
    fn value_shapes() {
        let v: CommandValue = serde_json::from_str("3").unwrap();
        assert_eq!(v, CommandValue::Integer(3));
        let v: CommandValue = serde_json::from_str("true").unwrap();
        assert_eq!(v, CommandValue::Boolean(true));
        let v: CommandValue = serde_json::from_str("\"01ABC\"").unwrap();
        assert_eq!(v, CommandValue::String("01ABC".into()));
        assert!(CommandOptionType::User.accepts(&v));
        assert!(!CommandOptionType::Integer.accepts(&v));
    }
}
