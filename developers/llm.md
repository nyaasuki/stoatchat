# Stoat bot API (chat2.nyaasuki.com) — reference for agents

Plain-text reference for writing a bot against this Stoat instance. Every
field, route and error below exists on this server. Human tutorial (Chinese):
https://chat2.nyaasuki.com/developers/

Sections marked **[custom]** exist only on this instance (fork
`nyaasuki/stoatchat`, branch `custom`); they are not in upstream Stoat/Revolt
and upstream SDKs do not know them. Everything else is upstream Stoat API v0.

## 1. Endpoints

| What | Value |
| --- | --- |
| REST base | `https://chat2.nyaasuki.com/api` |
| WebSocket | `wss://chat2.nyaasuki.com/ws` |
| Server config (no auth) | `GET https://chat2.nyaasuki.com/api/` → JSON with `ws`, `features`, `revolt` (version) |
| Files (upload / download) | `https://chat2.nyaasuki.com/autumn` |

All REST bodies are JSON (`Content-Type: application/json`). IDs are 26-char
ULIDs (time-sortable strings). Timestamps are ISO 8601.

## 2. Getting a bot

1. A human user creates it in the desktop client: Settings → 我的机器人 →
   创建机器人 (or `POST /bots/create` `{"name": "my_bot"}` with a user session).
   Name: 2–32 chars, letters, digits, `_`, `.`, `-`.
2. The token (64 chars) is shown on the bot's page. Treat it as a password.
   Reset: `PATCH /bots/{id}` `{"remove":["Token"]}` (logs the bot out everywhere).
3. Add it to a server: on the bot's page pick a server under 加到服务器, or
   `POST /bots/{id}/invite` `{"server": "<server id>"}` (inviter needs
   ManageServer in that server). Bot id == bot user id.
4. Give it permissions with a role in server settings like any member.

## 3. Authentication

- REST: header `X-Bot-Token: <token>` on every request.
- WebSocket: connect to `wss://chat2.nyaasuki.com/ws?version=1&format=json`
  and send `{"type":"Authenticate","token":"<token>"}` as the first message.
  (`&token=<token>` in the URL also works but puts the token in access logs;
  avoid it.)
- A user account uses `X-Session-Token` instead; bots never do.

## 4. WebSocket protocol

Messages are JSON objects with a `type` field. Connect with `version=1&format=json`.

Server → client, in order on connect:
1. `{"type":"Authenticated"}`
2. `{"type":"Ready","users":[...],"servers":[...],"channels":[...],"members":[...],"emojis":[...]}`
   — everything the bot can see. `members` contains only the bot's own member
   objects. Optional query `ready=users&ready=servers...` limits the fields.

Client → server:
- `{"type":"Ping","data":<number>}` → server answers `{"type":"Pong","data":<same>}`.
  Send every 20–30 s; reconnect if no Pong within ~10 s.
- `{"type":"BeginTyping","channel":"<id>"}` / `{"type":"EndTyping","channel":"<id>"}`

Reconnect with exponential backoff (1 s, 2 s, 4 s … max 60 s). Events missed
while disconnected are not replayed; refetch with REST if needed.

Events a bot commonly handles (all carry `type`):

| type | Payload (besides `type`) | Notes |
| --- | --- | --- |
| `Message` | a Message object (§5) | every new message in channels the bot can see, including its own |
| `MessageUpdate` | `id`, `channel`, `data` (partial Message), `clear` | edits |
| `MessageDelete` | `id`, `channel` | |
| `MessageReact` / `MessageUnreact` | `id`, `channel_id`, `user_id`, `emoji_id` | |
| `ChannelCreate` | a Channel object | |
| `ChannelUpdate` | `id`, `data` (partial Channel), `clear` | |
| `ChannelDelete` | `id` | |
| `ServerMemberJoin` | `id` (server), `user`, `member` | |
| `ServerMemberLeave` | `id` (server), `user`, `reason` | `reason`: `Leave`, `Kick`, `Ban` |
| `ServerCreate` | `id`, `server`, `channels`, `emojis` | the bot was added to a server |
| `ServerDelete` | `id` | the bot was removed |
| `VoiceChannelJoin` / `VoiceChannelLeave` | `id` (channel), `state` / `user` | |
| `CommandInvoke` **[custom]** | see §7.3 | only sent to the bot whose command was run |
| `Bulk` | `v`: array of events | handle each element |

Unknown `type` values must be ignored (new events get added).

## 5. Objects

Message:

```jsonc
{
  "_id": "01J…",              // message id
  "channel": "01J…",
  "author": "01J…",           // user id (or webhook id)
  "user": { … },              // author User, sometimes present
  "member": { … },            // author Member in servers, sometimes present
  "content": "text",          // optional
  "attachments": [ File ],    // optional
  "embeds": [ Embed ],        // optional
  "mentions": ["user id"],    // optional
  "replies": ["message id"],  // optional
  "masquerade": { "name": "…", "avatar": "https://…", "colour": "#ff99cc" }, // optional
  "edited": "2026-…",         // optional
  "flags": 0                  // upstream values: 1 = SuppressNotifications, 2 = MentionsEveryone, 3 = MentionsOnline
}
```

User: `_id`, `username`, `discriminator`, `display_name?`, `avatar?` (File),
`bot?` (`{"owner": "<id>"}` when the user is a bot), `online?`, `status?`.

Member: `_id: {"server": "<id>", "user": "<id>"}`, `joined_at`, `nickname?`,
`avatar?`, `roles?: [role id]`, `timeout?`.

Channel (`channel_type` discriminates):
- `TextChannel`: `_id`, `server`, `name`, `description?`, `default_permissions?`
  (`{"a": allow, "d": deny}`), `role_permissions?` (`{role id: {"a","d"}}`),
  `user_permissions?` **[custom]** (`{user id: {"a","d"}}`, per-member overrides),
  `voice?` (`{"max_users"?}` — present means the channel has voice), `nsfw?`.
- `DirectMessage`: `_id`, `recipients: [2 ids]`, `active`.
- `Group`: `_id`, `name`, `owner`, `recipients`, `permissions?`.

File: `_id`, `tag`, `filename`, `content_type`, `size`, `metadata`. URL:
`https://chat2.nyaasuki.com/autumn/{tag}/{_id}`.

## 6. REST routes bots use most

Message text uses Markdown. Mention a user with `<@user_id>`, a channel with
`<#channel_id>`, a role with `<%role_id>`. Max content length 2000 **UTF-8
bytes** (content + embed descriptions together) — about 666 Chinese characters.

| Action | Route | Body / notes | Needs |
| --- | --- | --- | --- |
| Who am I | `GET /users/@me` | | |
| Send message | `POST /channels/{channel}/messages` | `{"content"?, "replies"?: [{"id","mention":bool}], "embeds"?: [SendableEmbed], "masquerade"?, "attachments"?: [file id], "interactions"?: {"reactions": [emoji], "restrict_reactions": bool}, "components"?: [row] **[custom]** §7.8, "interaction"?: id **[custom]** §7.5}`; header `Idempotency-Key` optional | SendMessage (+SendEmbeds, UploadFiles, Masquerade) |
| Edit own message | `PATCH /channels/{channel}/messages/{id}` | `{"content"?, "embeds"?, "components"? **[custom]**}` | author only |
| Delete message | `DELETE /channels/{channel}/messages/{id}` | | own, or ManageMessages |
| Fetch messages | `GET /channels/{channel}/messages?limit=50&before=<id>&include_users=true` | | ReadMessageHistory |
| React | `PUT /channels/{channel}/messages/{id}/reactions/{emoji}` | emoji = unicode or custom emoji id | React |
| Fetch channel | `GET /channels/{channel}` | | ViewChannel |
| Fetch server | `GET /servers/{server}` | | member |
| Fetch members | `GET /servers/{server}/members` | → `{"members":[…],"users":[…]}` | member |
| Fetch one member | `GET /servers/{server}/members/{user}` | | member |
| Fetch user | `GET /users/{user}` | | |
| Open DM | `GET /users/{user}/dm` | → DirectMessage channel | |
| Create channel | `POST /servers/{server}/channels` | `{"type": "Text"｜"Voice", "name": 1–32, "description"?, "nsfw"?, "default_permissions"?, "role_permissions"?, "user_permissions"?}` — the three permission fields are **[custom]**, see §8 | ManageChannel (+ManagePermissions when setting permissions) |
| Edit channel | `PATCH /channels/{channel}` | `{"name"?, "description"?, "nsfw"?}` | ManageChannel |
| Delete channel | `DELETE /channels/{channel}` | | ManageChannel |
| Default channel permissions | `PUT /channels/{channel}/permissions/default` | `{"permissions": {"allow": n, "deny": n}}` | ManagePermissions |
| Role channel permissions | `PUT /channels/{channel}/permissions/{role}` | `{"permissions": {"allow": n, "deny": n}}` | ManagePermissions, role ranked below yours |
| Member channel permissions **[custom]** | `PUT /channels/{channel}/permissions/users/{user}` | `{"permissions": {"allow": n, "deny": n}}` | ManagePermissions, see §8 |
| Remove member channel permissions **[custom]** | `DELETE /channels/{channel}/permissions/users/{user}` | | ManagePermissions |

SendableEmbed: `{"title"?, "description"?, "url"?, "icon_url"?, "colour"?: CSS colour, "media"?: file id}`.
Max 5 embeds per message.

## 7. Slash commands, buttons and select menus **[custom]**

Users type `/` in the desktop client, pick a command, fill options and run it.
Running a command posts **nothing** in the channel. The bot receives a
`CommandInvoke` event and may answer with a normal message, a private reply
only the caller sees, or both. The official web client does not show the
command picker; there `/…` is sent as ordinary text.

### 7.1 Register commands

`PUT /bots/{bot_id}/commands` — bot token, or the owner's session. Replaces the
whole list; `{"commands": []}` removes all. Returns the stored list.
`GET /bots/{bot_id}/commands` returns it.

```jsonc
{
  "commands": [
    {
      "name": "私密频道",               // 1–32 chars; letters/digits of any script, "_" or "-"; no upper case letters (any script); unique
      "description": "开一个只有你们能看见的频道", // 1–100 chars
      "options": [                        // optional, max 10, required ones first, names unique
        {
          "name": "成员",
          "description": "谁能进",
          "type": "user",                 // string | integer | boolean | user | channel | role
          "required": true                // default false
        },
        {
          "name": "歌名",
          "description": "边打边从机器人那里找",
          "type": "string",
          "autocomplete": true            // optional, string / integer only, not with choices (§7.10)
        },
        {
          "name": "分钟",
          "description": "多久后关闭",
          "type": "integer",
          "choices": [                    // optional, max 25, only for string / integer; values unique, string values ≤ 100 chars
            { "name": "30 分钟", "value": 30 },
            { "name": "1 小时", "value": 60 }
          ]
        }
      ],
      "permissions": 1                    // optional channel permission bits the caller must have (§10); hidden otherwise; only known bits
    }
  ]
}
```

Limits: 50 commands per bot. Invalid lists → `400 FailedValidation` with a
message naming the problem.

### 7.2 What clients see

`GET /channels/{channel}/commands` (any user who can see the channel) →

```json
[ { "bot": "<bot id>", "commands": [ BotCommand, … ] } ]
```

Only bots that are in the channel and can see it **and send messages in it**
are listed, and only commands whose `permissions` the caller has. A caller
without SendMessage in the channel gets an empty list.

### 7.3 Invocation

The client calls `POST /channels/{channel}/commands`
`{"bot": "<id>", "command": "<name>", "options": [{"name": "…", "value": …}]}`.
The server checks, in order: caller is not a bot; caller has ViewChannel and
SendMessage; bot is in the channel and can see it and send messages; command
exists; caller has its `permissions`; options are valid (known names, given
once, required present, right JSON type, value among `choices`, a `user` value
is a member of the server / recipient of the DM, a `channel` value is in the
same server **and the caller can see it**, a `role` value exists in the
server); the bot is online (has a WebSocket open). Response
`{"id": "<interaction id>"}`. Rate limit and slowmode: invoking shares the
"send message" bucket (§11); slowmode is not applied.

**What the server does not check:** whether the caller may *do* the thing with
the member / channel / role they named (e.g. kick that member, close that
channel). Check that in the bot before acting with the bot's own permissions,
or the bot becomes a way around the permission system. `member.roles` in the
event and `GET /servers/{server}/members/{user}` help with that.

The bot then receives on its WebSocket:

```jsonc
{
  "type": "CommandInvoke",
  "id": "01J…",               // interaction id, valid 15 minutes
  "command": "私密频道",
  "options": [                 // validated, in the order the user gave them
    { "name": "成员", "value": "01J…user id" },
    { "name": "分钟", "value": 30 }
  ],
  "channel": "01J…",
  "server": "01J…",           // absent in DMs / groups
  "user": { User },            // who ran it
  "member": { Member }         // absent in DMs / groups
}
```

Value JSON types: `string`, `user`, `channel`, `role` → string; `integer` →
number; `boolean` → true/false.

A bot should answer within a few seconds; the client shows a "waiting" line
and gives up after about 15 s. If the work takes longer, **defer** first
(§7.6): the client then keeps waiting up to 15 minutes.

Every WebSocket connection of the bot receives the event. Run one connection
per bot, or deduplicate by interaction `id`.

### 7.4 Private replies ("仅你可见")

`POST /channels/{channel}/ephemeral` — bots only.

```jsonc
{
  "interaction": "01J…",   // answer this invocation; user defaults to the caller
  "user": "01J…",          // required when there is no interaction; must be able to see the channel
  "content": "频道已开好：<#01J…>",
  "embeds": [ { "title": "…", "description": "…", "colour": "#f5a3c7" } ] // no "media"
}
```

Needs ViewChannel + SendMessage (+ SendEmbeds when used) in that channel. Same
length limits as a normal message. No `masquerade`: private messages always
show the bot's real name and avatar. Rate limit: shares the "send message"
bucket (§11). Returns:

```jsonc
{ "message": Message, "interaction": "01J…"?, "command": "私密频道"? }
```

The target user gets the same object as a WebSocket event
`{"type": "EphemeralMessage", "message": …, "interaction"?, "command"?}`.
The message is never stored: it cannot be fetched, edited, deleted, replied
to or reacted to, and it is gone after the user reloads. Without
`interaction` a bot can still send proactive private notices (for example
"this channel closes in 5 minutes") to anyone who can see the channel. The
server logs every private message (bot, user, channel, no content).

The returned object also carries `"kind": "command" | "component"` when it
answers an interaction (a click answers with the button label in `command`).

### 7.5 Public replies show who used the command

Send a normal message (`POST /channels/{channel}/messages`) with
`"interaction": "<interaction id>"` to answer in public. The server checks the
interaction is this bot's, in this channel and under 15 minutes old
(otherwise `UnknownInteraction`), and stores on the message:

```jsonc
"interaction": { "id": "01J…", "user": "<who ran it / clicked>", "kind": "command", "name": "抽签" }
// kind "component": name is the button label or the select menu placeholder
// kind "modal": name is the title of the submitted form (§7.9)
```

New clients show "某某 使用了 /抽签" (or "某某 点了 报名") above the message.
Only bots may set `interaction`.

### 7.6 Defer, and edit a private reply

`POST /channels/{channel}/interactions/{interaction id}/defer` — bots only, no
body, 204. The user who ran the command or clicked receives
`{"type": "InteractionDeferred", "id": "01J…", "channel": "01J…"}`; their
client shows "正在处理…" and waits up to 15 minutes instead of 15 seconds.
Then answer as usual (private reply, public reply with `interaction`, or edit).

`PATCH /channels/{channel}/ephemeral/{message id}` — bots only, body
`{"content"?, "embeds"?}` (same rules as sending; at least one non-empty).
Replaces a private message this bot sent in this channel in the last 15
minutes (otherwise 404). Only the user who sees it receives
`{"type": "EphemeralMessageUpdate", "id", "channel", "content"?, "embeds"?}`
(absent = cleared). Typical use: send "处理中…" privately, then edit it into the
result.

### 7.7 Preset reactions

`"interactions": {"reactions": ["🎮", "🎬"], "restrict_reactions": true}` on
send (§6) puts those reactions under the message from the start, shown even
with 0 clicks, in this order. With `restrict_reactions` users can only use
those. The bot sees clicks as normal `MessageReact` / `MessageUnreact` events.
Good for quick polls; use buttons (§7.8) when the bot must answer the click.

### 7.8 Buttons and select menus

Bots may add `"components"` when sending (§6) or editing a message: up to 5
rows, each with 1–5 buttons or exactly one select menu. Content or embeds are
still required (old clients only show those).

```jsonc
"components": [
  { "type": "row", "items": [
    { "type": "button", "id": "join", "label": "报名", "emoji": "✋", "style": "success" },
    { "type": "button", "id": "leave", "label": "取消", "style": "danger" },
    { "type": "button", "label": "规则", "style": "link", "url": "https://example.com/rules" }
  ] },
  { "type": "row", "items": [
    { "type": "select", "id": "role", "placeholder": "选你的游戏", "min": 0, "max": 3, "options": [
      { "label": "FF14", "value": "ff14", "emoji": "⚔️", "description": "最终幻想 14" },
      { "label": "怪猎", "value": "mh" }
    ] }
  ] }
]
```

Rules: `style` is `primary` | `secondary` (default) | `success` | `danger` |
`link`. Non-link buttons need `id` (1–100 chars, unique in the message) and a
`label` (≤80) or `emoji` (a unicode emoji or a 26-char custom emoji id;
shortcodes like `:smile:` and other text, in any script, are refused; letter-like
emoji such as ℹ️ Ⓜ️ 🅰️ need their U+FE0F); link buttons need an
http(s) `url` (≤512) and no `id` — clicking opens the page and never reaches
the bot. Select menus: `id`, 1–25 `options` (`label`, `value` 1–100 chars,
values unique; `description` ≤100, `emoji`, `default`), `min` 0–25 (default 1),
`max` 1–25 (default 1, ≤ number of options), `placeholder` ≤100. Any item can
be `"disabled": true`. Invalid → `FailedValidation`.

Edit with `PATCH /channels/{channel}/messages/{id}` `{"components": [...]}`;
`[]` removes them. Changing only `components` does not mark the message as
edited — use it to update counts or close a poll (`disabled`).

When a user clicks (anyone who can **see** the channel may click; sending
messages is not needed, but members in timeout get `MissingPermission`
`SendMessage`), the server checks the component exists and isn't
disabled, the picked values are options of the menu and their count is within
`min`–`max`, and the bot is online and still sees the channel, then sends the
bot only:

```jsonc
{
  "type": "ComponentInteract",
  "id": "01J…",          // interaction id, valid 15 minutes
  "channel": "01J…", "server": "01J…"?,
  "message": "01J…",     // the message the component is on
  "component": "join",   // button / select id
  "values": ["ff14"]?,   // select menus only
  "user": { User }, "member": { Member }?
}
```

Answer within 15 s or defer (§7.6), with a private reply (§7.4, `interaction`),
a public reply (§7.5) and/or an edit of the message. Nothing is posted in the
channel by the click itself; the clicking client shows a spinner on the
button until one of those arrives. Clicks share the "send message" rate-limit
bucket (§11). Selecting does not remember anything per user: if you need
"current choice" state, keep it in the bot.

### 7.9 Forms (modals)

A bot can answer a command (§7.3), a button / select menu click (§7.8) with a
form that pops up for the user who ran or clicked it; the user fills it in and
submits. Good for sign-ups, feedback, anything with long text or several fields.

`POST /channels/{channel}/interactions/{interaction id}/modal` — bots only:

```jsonc
{
  "id": "signup",                 // 1–100 chars, sent back with the answers
  "title": "活动报名",              // 1–45 chars
  "fields": [                     // 1–5, ids unique
    { "type": "text", "id": "name", "label": "名字",   // label 1–45
      "placeholder": "群里的昵称",   // optional, ≤100 (also on select)
      "description": "方便点名",     // optional, ≤100, small text under the label (also on select)
      "max_length": 20 },          // optional 1–4000 (default 4000); "min_length" 0–4000 (default 0)
    { "type": "text", "id": "note", "label": "备注",
      "style": "paragraph",        // "short" (one line, default) | "paragraph"
      "required": false,           // default true; a required field can't be blank or only spaces
      "value": "无" },              // optional prefilled text, ≤ max_length
    { "type": "select", "id": "day", "label": "哪天来",
      "min": 1, "max": 2,          // same rules and defaults as a select menu (§7.8); min 0 = optional
      "options": [ { "label": "周六", "value": "sat" }, { "label": "周日", "value": "sun", "default": true } ] }
  ]
}
```

Response `{"id": "<form id>"}`. Rules, checked in this order after the body:
the interaction is this bot's and in this channel (else `404
UnknownInteraction`); it isn't itself a submitted form; it is **at most 15
seconds old**; the form is the bot's **first answer** to it — no private reply,
public reply or defer before (a form *is* the answer, so don't defer first; if
you may need a form, decide quickly). Breaking one of these → `400
FailedValidation` saying which. The user receives
`{"type": "ModalOpen", "id", "interaction", "channel", "bot", "title", "fields"}`
and their client pops the form up (only on the device that started it).

The client submits with `POST /channels/{channel}/modals/{form id}`
`{"fields": [{"id": "name", "value": "岛风"}, {"id": "day", "values": ["sat"]}]}`
— once, within 15 minutes; members in timeout can't. The server checks every
answer against the form (lengths, required, picks are options and within
`min`–`max`) and that the bot is online and still sees the channel, then
sends the bot only:

```jsonc
{
  "type": "ModalSubmit",
  "id": "01J…",            // NEW interaction id, valid 15 minutes
  "modal": "signup",        // your form id
  "interaction": "01J…",   // the interaction that opened the form
  "fields": [               // every field, in the form's order
    { "id": "name", "value": "岛风" },
    { "id": "note", "value": "" },        // blank optional text → ""
    { "id": "day", "values": ["sat"] }    // unpicked optional menu → []
  ],
  "channel": "01J…", "server": "01J…"?,
  "message": "01J…"?,      // when a button / select menu opened the form
  "user": { User }, "member": { Member }?
}
```

Answer the new `id` like a command: private reply (§7.4), public reply
(§7.5 — shown as "某某 提交了 活动报名", `kind: "modal"`, `name` = the form's
title), defer (§7.6), or editing the message. A submitted form can't open
another form. If the user closes the form nothing is sent. Submitting shares
the "send message" rate-limit bucket (§11). Still treat answers as untrusted
user input (they are checked only against the form's shape).

### 7.10 Autocomplete

Mark a `string` or `integer` option with `"autocomplete": true` (not together
with `choices`). While the user types it, their client (after a short pause)
calls `POST /channels/{channel}/autocomplete`
`{"bot", "command", "focused": "<option name>", "value": "<typed so far, ≤100>", "options": [ …other options already filled… ]}`
(same checks as running the command, except that nothing is required; the
other options must be known and of the right type, and a `user` / `channel` /
`role` value that doesn't point to something the caller could pass when
running the command — e.g. a channel they can't see — is **left out** of the
event rather than rejected, since it may still be half typed), and the bot
receives:

```jsonc
{
  "type": "CommandAutocomplete",
  "id": "01J…",          // answer within 3 seconds
  "command": "点歌", "focused": "歌名", "value": "晴",
  "options": [ { "name": "几首", "value": 3 } ],
  "channel": "01J…", "server": "01J…"?, "user": "<user id>"
}
```

Answer with `POST /channels/{channel}/autocomplete/{id}` — bots only, 204:

```json
{ "choices": [ { "name": "晴天 — 周杰伦", "value": "qingtian" }, { "name": "晴天娃娃", "value": "wawa" } ] }
```

Up to 25; `name` 1–100 chars, values unique, of the option's type (string ≤
100 chars, or a number for integer options); `[]` = nothing found. Each request
can be answered **once** and only within 3 seconds (later → `404
UnknownInteraction`); a malformed answer → `400 FailedValidation` and you may
still send a correct one in time. The user's client gets
`{"type": "AutocompleteResult", "id", "channel", "choices"}` and lists them.
Suggestions are only hints: the value the user finally runs is **not** checked
against them — validate it in the bot. Asking has its own rate-limit bucket
(§11); answer quickly and cheaply (cache, cap work per request), as a request
arrives on almost every pause in typing.

## 8. Private channels and per-member permissions **[custom]**

A server text or voice channel can carry permission overrides for single
members (`user_permissions`, like Discord member overwrites). They apply
**last**, after the channel's role overrides, so a member override beats
everything else (the server owner and privileged accounts still have all
permissions).

Rules for `PUT /channels/{channel}/permissions/users/{user}`, `DELETE …` and
for permissions given when creating a channel:
- the caller needs ManagePermissions (server-level when creating,
  channel-level otherwise);
- the caller can only allow bits they have themselves; removing an
  override moves its bits back to neutral and follows the same rule
  (`403 CannotGiveMissingPermissions`);
- allows have no rank check (a bot can let anyone in), but a non-owner may
  only **add deny bits** for themselves or members ranked below them
  (`403 NotElevated`); role overrides given at creation also need the role
  ranked below the caller (`NotElevated`);
- `PUT` and creating need the user to be a current member of the server
  (`404 NotFound` / `UnknownUser`); `DELETE` doesn't, so leftovers can be
  cleared, and deleting a missing entry succeeds without changing anything;
- a non-owner can't take away their own ViewChannel
  (`CannotRemoveOwnChannelView`), so a bot creating a private channel must
  give itself ViewChannel;
- at most 100 member entries per channel (`400 FailedValidation`), and at
  most 100 role and 100 member entries when creating.

Changes take effect immediately: the channel appears (`ChannelCreate`) or
disappears (`ChannelDelete`) on the affected member's connections, voice
permissions of people already in the call are re-synced (a member who loses
ViewChannel or Connect is taken out of the call), and the change is
audit-logged as a channel edit. When a member leaves, is kicked or banned,
their overrides in that server are deleted.

Recipe — a channel only some members (and the bot) can see:

```jsonc
// POST /servers/{server}/channels
{
  "type": "Text",                                         // or "Voice"
  "name": "私密-小组",
  "default_permissions": { "allow": 0, "deny": 1048576 }, // everyone: no ViewChannel (1<<20)
  "user_permissions": {
    "<bot id>":  { "allow": 1048576, "deny": 0 },         // the bot keeps access
    "<user id>": { "allow": 1048576, "deny": 0 }          // each invited member
  }
}
```

Add someone later: `PUT /channels/{id}/permissions/users/{user}`
`{"permissions": {"allow": 1048576, "deny": 0}}`. Remove them: `DELETE` the
same path. Close the channel: `DELETE /channels/{id}` (needs ManageChannel).

Because of the upstream order (§10), a server role whose own permissions
explicitly *allow* ViewChannel still sees the channel. Roles don't do that by
default; if a server has such a role, add it to `role_permissions` with
`{"allow": 0, "deny": 1048576}` (the bot's role must rank above it).

Auto-closing (after a time, when idle, when a voice channel empties) is the
bot's job: it receives `Message`, `VoiceChannelJoin` and `VoiceChannelLeave`
events and can delete the channel. Persist deadlines and re-check them on
start-up so a restart doesn't leave channels open.

## 9. Errors

Errors are JSON: `{"type": "<ErrorType>", …extra fields, "location"?}`.

| HTTP | type | Meaning |
| --- | --- | --- |
| 400 | `FailedValidation` (`error`) | body or command list invalid; `error` says what |
| 400 | `IsBot` / `IsNotBot` | route not for bots / only for bots |
| 400 | `EmptyMessage`, `PayloadTooLarge`, `TooManyEmbeds` (`max`) | message body |
| 400 | `InvalidOperation`, `InvalidProperty` | e.g. ephemeral without user, embed media in ephemeral |
| 401 | `InvalidSession` | bad or reset token |
| 403 | `MissingPermission` (`permission`) | the bot (or caller) lacks a channel permission; `permission` is its name, e.g. `"ManageChannel"` |
| 403 | `NotElevated` | role ranked too high, or adding a deny for a member not ranked below you |
| 403 | `CannotGiveMissingPermissions` | tried to allow / deny a permission you don't have |
| 403 | `CannotRemoveOwnChannelView` | the change would hide the channel from you |
| 404 | `NotFound`, `UnknownChannel`, `UnknownUser` | |
| 404 | `UnknownCommand` **[custom]** | no such bot / command here |
| 404 | `UnknownInteraction` **[custom]** | interaction expired (15 min), not this bot's, or another channel; or a click on an unknown component / a message without one; a form already submitted or expired; an autocomplete request already answered or older than 3 s |
| 429 | body `{"retry_after": <ms>}` | rate limited, see §11 |
| 503 | `BotOffline` **[custom]** | the bot has no WebSocket connection |

## 10. Permission bits (channel)

Permission values are 64-bit integers; send them as JSON numbers.

| Bit | Name | | Bit | Name |
| --- | --- | --- | --- | --- |
| 1<<0 | ManageChannel | | 1<<22 | SendMessage |
| 1<<1 | ManageServer | | 1<<23 | ManageMessages |
| 1<<2 | ManagePermissions | | 1<<24 | ManageWebhooks |
| 1<<3 | ManageRole | | 1<<25 | InviteOthers |
| 1<<4 | ManageCustomisation | | 1<<26 | SendEmbeds |
| 1<<6 | KickMembers | | 1<<27 | UploadFiles |
| 1<<7 | BanMembers | | 1<<28 | Masquerade |
| 1<<8 | TimeoutMembers | | 1<<29 | React |
| 1<<9 | AssignRoles | | 1<<30 | Connect (voice) |
| 1<<10 | ChangeNickname | | 1<<31 | Speak |
| 1<<11 | ManageNicknames | | 1<<32 | Video |
| 1<<12 | ChangeAvatar | | 1<<33 | MuteMembers |
| 1<<13 | RemoveAvatars | | 1<<34 | DeafenMembers |
| 1<<20 | ViewChannel | | 1<<35 | MoveMembers |
| 1<<21 | ReadMessageHistory | | 1<<36 | Listen |
| | | | 1<<37 | MentionEveryone |
| | | | 1<<38 | MentionRoles |
| | | | 1<<39 | BypassSlowmode |
| | | | 1<<40 | ViewAuditLogs |
| | | | 1<<41 | UseExternalEmojis |

How a member's channel permissions are computed (upstream order): server
default permissions → channel `default_permissions` → each of the member's
server roles (by rank) → channel
`role_permissions` for those roles → the member's own `user_permissions`
entry **[custom]**. Without ViewChannel the result is no permissions at all;
a timeout restricts it further. Server owner has everything. Quirk: a server
role that explicitly *allows* ViewChannel overrides a channel default that
denies it (see §8).

## 11. Rate limits

Responses carry `X-RateLimit-Limit`, `X-RateLimit-Remaining`,
`X-RateLimit-Reset-After` (ms) and `X-RateLimit-Bucket`. On 429 wait
`Reset-After` (or the body's `retry_after`) and retry. Defaults: sending
messages, running commands, clicking buttons / select menus, submitting forms and private replies share one bucket, 7 per 7 s per
user and channel; asking for autocomplete 20 per 10 s per user and channel; a bot answering autocomplete 100 per 10 s across
all channels; other channel routes 15 per 10 s; `/bots` routes 10 per 10 s. Slowmode applies
to bots unless they have BypassSlowmode.

## 12. Minimal bot (Node.js 22+, no dependencies)

```js
const TOKEN = process.env.BOT_TOKEN;
const API = "https://chat2.nyaasuki.com/api";
const WS = "wss://chat2.nyaasuki.com/ws";

const api = (method, path, body) =>
  fetch(API + path, {
    method,
    headers: { "X-Bot-Token": TOKEN, "Content-Type": "application/json" },
    body: body && JSON.stringify(body),
  }).then(async (r) => {
    const data = r.status === 204 ? null : await r.json();
    if (!r.ok) throw Object.assign(new Error(data?.type ?? r.status), { data });
    return data;
  });

let me;
await api("PUT", `/bots/${(me = await api("GET", "/users/@me"))._id}/commands`, {
  commands: [{ name: "ping", description: "看看机器人在不在" }],
});

function connect(delay = 1000) {
  const ws = new WebSocket(`${WS}?version=1&format=json`);
  let timer;
  ws.onopen = () => {
    ws.send(JSON.stringify({ type: "Authenticate", token: TOKEN }));
    timer = setInterval(() => ws.send(JSON.stringify({ type: "Ping", data: Date.now() })), 20000);
  };
  ws.onclose = () => { clearInterval(timer); setTimeout(() => connect(Math.min(delay * 2, 60000)), delay); };
  ws.onmessage = async ({ data }) => {
    const event = JSON.parse(data);
    for (const e of event.type === "Bulk" ? event.v : [event]) await handle(e).catch(console.error);
  };
}

async function handle(e) {
  if (e.type === "Ready") console.log("ready as", me.username);
  if (e.type === "Message" && e.author !== me._id && e.content === "!ping")
    await api("POST", `/channels/${e.channel}/messages`, { content: "pong", replies: [{ id: e._id, mention: false }] });
  if (e.type === "CommandInvoke" && e.command === "ping")
    await api("POST", `/channels/${e.channel}/ephemeral`, { interaction: e.id, content: "在的～（只有你能看到这条）" });
}

connect();
```
