# nyaasuki/stoatchat 分支改动说明

这是 [stoatchat/stoatchat](https://github.com/stoatchat/stoatchat) 的自用 fork，只服务于自建实例，不向上游提交。
相比上游多了下面这些改动，其他行为保持一致。

## 分支约定

| 分支 | 用途 |
| --- | --- |
| `main` | 只用来同步上游，内容始终与 `stoatchat/stoatchat` 的 `main` 一致，不放自己的改动 |
| `custom` | 我们自己的版本（默认分支），所有改动都提 PR 到这里，镜像从这里构建 |
| `claude/*` 等 | 临时开发分支，合并进 `custom` 后可以删除 |

## 1. 正在玩的游戏（`status.activity`）

用户的 `status` 多了一个可选的 `activity` 字段：

```jsonc
{
  "status": {
    "text": "自定义状态",
    "presence": "Online",
    "activity": {
      "type": "Playing",                 // Playing | Listening | Watching，默认 Playing
      "name": "Stardew Valley",          // 1–128 字
      "application_id": "steam:413150",  // 可选，1–64 字，客户端自定义的应用标识
      "icon_url": "https://…/icon.png",  // 可选，必须是 https，最长 512
      "started_at": "2026-12-04T12:00:00Z" // 可选，不传则由服务器填当前时间
    }
  }
}
```

- **设置**：`PATCH /users/@me`，body 为 `{ "status": { "activity": { … } } }`。只改 activity 时不会动自定义状态文字，反之亦然。
- **清除**：`PATCH /users/@me`，body 为 `{ "remove": ["StatusActivity"] }`。
- **推送**：通过现有的 `UserUpdate` 事件下发（`data.status` 是完整的新 status，清除时 `clear` 里带 `StatusActivity`），能看到对方自定义状态的人就能看到。status 有变化（自定义状态文字、在线状态、activity）时，这个事件除了发到用户自己的话题，还会用同一个 `event_id` 发到他所在的每个服务器话题，所以只是同服的人也能实时收到。events 服务按接收者裁剪，规则和 HTTP 返回给别人的用户对象一致：互相之间有拉黑（任一方拉黑）就不发 status，HTTP 返回的用户对象也一样（不显示在线和状态）；隐身的人对别人显示为离线（`online: false`，不带 presence 和 activity），切换隐身时事件里会带上对外的 `online`；一直隐身时改状态不发给服务器；没有在线连接时事件里不带 activity。
- **隐私与清理**：
  - 状态为隐身（`Invisible`）时服务器不会保存 activity。
  - 对其他人，只有对方在线时才返回 activity；离线时自动隐藏。
  - 用户最后一个 WebSocket 连接断开时，events 服务会自动清除 activity。
  - 客户端仍应在游戏退出、或程序关闭前主动清除（用户可能同时开着网页端，桌面端断开不一定是最后一个连接）。

## 2. 自定义徽章（`custom_badges`）

上游的 `badges` 位图不变。另外新增一张实例级徽章表，用户对象多了 `custom_badges: string[]`（为空时不返回）。

```jsonc
// GET /custom/badges   （不需要登录）
[
  {
    "_id": "sakura",            // 小写字母、数字、_、-，最多 32 字
    "name": "樱花",
    "description": "早期测试者",  // 可选
    "icon_url": "https://…",    // 可选；客户端对已知 id 优先用内置像素图标
    "order": 1                  // 排序，小的在前
  }
]
```

管理接口（需要 `privileged` 账号，可用 `stoat-admin.sh admin <用户>` 设置）：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `PUT` | `/custom/badges/<id>` | 新建或覆盖徽章，body：`{ name, description?, icon_url?, order? }` |
| `DELETE` | `/custom/badges/<id>` | 删除徽章，并从所有用户身上收回 |
| `PUT` | `/users/<user>/custom_badges/<id>` | 发放徽章，返回更新后的用户 |
| `DELETE` | `/users/<user>/custom_badges/<id>` | 收回徽章，返回更新后的用户 |

发放和收回会触发该用户的 `UserUpdate` 事件（`data.custom_badges` 为完整列表）。重复发放或收回不存在的徽章返回 `NoEffect`（400），发放不存在的徽章返回 `NotFound`（404）。
徽章定义本身的增删不推送事件，客户端启动时拉一次 `GET /custom/badges` 即可，遇到不认识的 id 直接忽略。

## 消息搜索支持中文

上游的消息搜索（`POST /channels/<id>/search` 的 `query`）用 MongoDB 全文索引，它按空格和标点切词，中文、日文、韩文整句会被当成一个词，所以搜其中几个字永远搜不到。

本分支的做法：**查询里只要含中日韩文字，就改用不区分大小写的子串匹配**，范围限定在当前频道。

- 空格分隔的多个词都要出现（`原神 启动`）
- `"带空格的短语"` 作为一个整体匹配
- `-词` 排除包含该词的消息
- 这种搜索没有相关度分数，`sort: "Relevance"` 时按最新排序
- 纯英文等查询仍走原来的全文索引，行为不变

实现见 `crates/core/database/src/models/messages/search.rs`。频道消息量很大时子串匹配会慢一些，以当前规模不是问题。

## 新成员引导与自领身份组

### 可自领的身份组（`Role.self_assignable`）

身份组多了 `self_assignable: bool`（为 false 时不返回）。成员可以自己拿或放下这类身份组，不需要 `AssignRoles` 权限。

- **设置**：`PATCH /servers/<id>/roles/<role>`，body `{ "self_assignable": true }`。和改其他字段一样需要 `ManageRole`，并且只能改排在自己下面的身份组。机器人托管的身份组不能设。
- **权限上限**：可自领的身份组只能开下面这些权限（服务器级和任何频道的覆盖都算）：
  查看频道、读历史、发消息、邀请、发链接预览、上传文件、回应、连接/说话/视频/收听语音、改自己的昵称和头像、用外部表情。
  - 身份组已经有别的权限时，设为可自领会被拒绝（`SelfAssignableRoleTooPowerful`，400）。
  - 已经是可自领的身份组，再给它开别的权限（`PUT /servers/<id>/permissions/<role>`、`PUT /channels/<id>/permissions/<role>`）也会被拒绝。拒绝的只是"允许"，"禁止"随便设。
  - 以后上游新加的权限位默认都不在名单里。
- **权限计算时再截一次**：可自领的身份组在算权限时，"允许"只保留上面的名单（服务器级和频道覆盖都截），就算数据库里被别的途径写进了管理权限也不生效。
- **关掉可自领会收回**：把身份组改回不可自领时，所有成员身上的这个身份组会被一并拿掉（各自推送 `ServerMemberUpdate`），之后再给它开管理权限也不会落到当初自己领的人身上。想保留的成员由管理员重新手动分配。
- **不算排名**：可自领的身份组不参与成员排名的计算，所以自己拿一个排得很高的身份组既不能去管别人，也不能躲过踢出和封禁。
- **自己拿 / 放下**：`PATCH /servers/<id>/self_roles`，body `{ "add": [role…], "remove": [role…] }`，只改自己，返回自己的成员对象，并触发 `ServerMemberUpdate`。增删是原子的（`$pull` / `$addToSet`），不会把同时被管理员改过的身份组覆盖回去；`add` 和 `remove` 合计最多 300 个，重复的会去掉。写完后会再查一次，如果期间身份组被改成不可自领，会把刚加上的撤回并返回 `RoleNotSelfAssignable`。里面有任何一个不是可自领的身份组就整个拒绝（`RoleNotSelfAssignable`，403）；不存在的身份组返回 `InvalidRole`。

### 服务器引导（`Server.onboarding`）

```jsonc
{
  "onboarding": {
    "enabled": true,
    "welcome": "欢迎来玩！",             // 可选，最多 2000 字
    "rules_channel": "<频道 id>",       // 可选，必须是本服务器的频道
    "questions": [                      // 最多 5 个
      {
        "id": "games",                  // 1–32 字，问题之间不能重复
        "title": "你玩什么游戏？",       // 1–100 字
        "multiple": true,               // 可以多选
        "required": false,              // 必须回答
        "options": [                    // 1–10 个
          {
            "id": "mc",                 // 1–32 字，同一问题内不能重复
            "label": "Minecraft",       // 1–50 字
            "emoji": "⛏️",              // 可选
            "description": "生存服",    // 可选，最多 100 字
            "roles": ["<身份组 id>"]    // 最多 5 个，必须都是可自领的身份组
          }
        ]
      }
    ]
  }
}
```

- **设置**：`PATCH /servers/<id>`，body `{ "onboarding": { … } }`（整体替换），需要 `ManageServer`；清除用 `{ "remove": ["Onboarding"] }`。通过 `ServerUpdate` 推送。
- 同一请求里既设置又 `remove: ["Onboarding"]` 会直接返回 `FailedValidation`；校验都通过之后才会删除旧的图标和横幅。
- 选项里填了不是可自领的身份组会被拒绝（`RoleNotSelfAssignable`）。之后身份组被改成不可自领的话，客户端应当跳过它。
- 删除身份组时会从所有选项里去掉它；删除规则频道时会清掉 `rules_channel`。
- 空的 `PATCH /servers/<id>`（什么都不改）和获取服务器一样要求是成员，否则 404，免得外人借此读到引导配置。
- 语音：通话中权限变化重新同步时，`can_publish_data` 保持为 false（和加入时发的令牌一致）。上游原来会在同步时把它打开。
- 成员是否已经看过引导由客户端自己记（桌面端存在同步设置里），服务器不记录。

## 注册邮件改用验证码

注册（和注册后重发）发的不再是链接，而是 6 位数字验证码，邮件全中文、桌面端粉色样式（`templates/verify-code.html` / `.txt`，标题「【Stoat】注册验证码 123456」）。修改邮箱还是发链接。

- **验证**：`POST /auth/account/verify_code`，body `{ "email": "…", "code": "123456" }`（code 里的空格、横线会被忽略）。成功返回和 `/verify/<token>` 一样的 `{ "ticket": … }`，可以直接拿去 `/auth/session/login` 登录。
- **有效期** 15 分钟，只能用一次；输错一次返回 401 `{ "type": "InvalidVerificationCode", "attempts_left": N }`，连续输错 5 次作废。过期、作废、邮箱不存在、已经验证过都返回 `attempts_left: 0`，客户端提示重发。
- **重发**：`/auth/account/reverify`（以及用同一邮箱再注册一次）60 秒内不会再发，原来的验证码继续有效；接口照常返回 204，免得暴露邮箱是否存在。
- 6 位数字验证码不能走旧的 `/verify/<token>`（否则随便猜 6 位数字就可能命中任意账号）；上线前发出去的 32 位链接在过期前仍然可以用。
- 数据库：`verification` 的 `Pending` 多了可选的 `attempts`（为 0 时不写），老数据不用迁移。

## 机器人斜杠命令与私密回复

- `PUT/GET /bots/{id}/commands`：机器人（或它的主人）登记 / 读取自己的斜杠命令清单，整表替换。命令名可以用中文；参数类型 string / integer / boolean / user / channel / role，可带固定选项；可要求调用者在频道里有某些权限位。每个机器人最多 50 个命令，存在 `bots.commands`。
- `GET /channels/{id}/commands`：当前用户在这个频道能用的命令，按机器人分组（只列在频道里、看得见频道的机器人）。
- `POST /channels/{id}/commands`：运行命令。**不在频道里发消息**；服务器校验参数后把 `CommandInvoke` 事件只推给机器人的私有话题（`<bot_id>!`），调用记在 Redis `interaction:<id>`，15 分钟有效。机器人不在线返回 503 `BotOffline`。
- `POST /channels/{id}/ephemeral`：仅机器人。给某一个人看的消息（「仅你可见」），不入库，只推 `EphemeralMessage` 事件到那个人的私有话题。带 `interaction` 时自动发给调用者并带上命令名。
- 新错误：`UnknownCommand`（404）、`BotOffline`（503）、`UnknownInteraction`（404）。
- 官方网页端不认识这两个新事件，会忽略；在网页端敲 `/…` 仍当普通消息发出。
- 完整说明见 `developers/`（线上 https://chat2.nyaasuki.com/developers/ ，给 agent 的纯文本 `/developers/llm.md`）。改接口时一起改这两份文档。

## 机器人按钮、下拉菜单和交互回应

- 消息多了 `components`（仅机器人发 / 编辑时可带）：最多 5 行，每行 1–5 个按钮或 1 个文字下拉；校验在 `revolt_models::v0::check_components`。编辑时 `[]` 删掉（`FieldsMessage::Components`），只改按钮不标「已编辑」。
- `POST /channels/{id}/messages/{msg}/interact`：能看见频道的非机器人用户点按钮 / 选下拉。校验后生成交互（和斜杠命令同一个 Redis `interaction:<id>`，`kind = component`，记下消息 id），只推 `ComponentInteract` 给机器人。和发消息同一个限流桶。
- 机器人公开回复带 `interaction`：服务端核对后在消息上存 `interaction {id, user, kind, name}`，客户端显示「某某 使用了 /命令」或「某某 点了 按钮」。
- `POST /channels/{id}/interactions/{interaction}/defer`：推 `InteractionDeferred` 给用户，客户端最多等 15 分钟。
- `PATCH /channels/{id}/ephemeral/{msg}`：机器人 15 分钟内改自己的私密回复（发私密回复时记 Redis `ephemeral:<id>`），推 `EphemeralMessageUpdate` 给看的人。私密回复事件多了 `kind`。
- 新事件都走私有话题（`<id>!`），**部署要先 events 后 api**。数据库不用迁移。

## 按成员的频道权限（私密频道）

- 服务器频道多了 `user_permissions`（用户 ID → allow/deny），和 Discord 的成员权限覆盖一样，**在频道身份组覆盖之后最后生效**；单个计算和批量计算（`bulk_permissions`）都算上了。
- `PUT /channels/{id}/permissions/users/{user}`、`DELETE` 同路径：要「管理权限」；只能给出 / 禁止自己有的权限（删除也按这个规则）；不检查身份组排名；对象必须是本服务器成员；非服主不能把自己挡在外面。改完同步语音权限，审计日志记成频道编辑。
- 新看得见频道的成员不在频道话题里，所以额外往他的私有话题发一次 `ChannelUpdate`，events 会把它转成 `ChannelCreate`。
- `POST /servers/{id}/channels` 可直接带 `default_permissions`、`role_permissions`、`user_permissions`（要「管理权限」，规则同上，身份组要排在自己下面，建完自己必须看得见，各最多 100 条），频道一出现就是私密的。events 不再把 `ChannelCreate` 发给看不见这个频道的连接（上游会发）。
- 成员退出、被踢、被封禁时删掉他在这个服务器所有频道上的覆盖。
- 上游怪癖仍在：服务器身份组自身权限里显式「允许查看频道」会穿透频道默认禁止，见文档。

## 公告频道

- 服务器文字频道多了 `announcement`（布尔，默认 false，false 时不写进 JSON）。只是一个标记，给客户端换喇叭图标、把通知默认设成「所有消息」、在输入框位置显示只读提示；**谁能发言仍然只看频道权限**（客户端建公告频道时一次写好「@所有人 不能发消息、选中的身份组能发」）。
- `POST /servers/{id}/channels` 和 `PATCH /channels/{id}` 都能带 `announcement`（改要「管理频道」）。语音频道不能是公告频道：建的时候忽略，改的时候返回 400 `InvalidOperation`。
- 老客户端和官方网页端不认识这个字段，公告频道在它们那里就是一个普通的（按权限只读的）文字频道。

## 论坛频道

- 服务器文字频道多了 `forum`（`ForumSettings`，没有就不是论坛）：标签（最多 20 个，`id` / `name` / `emoji` / `moderated`）、`require_tag`、`guidelines`（≤2000 字）、`sort_by_created`、`gallery`、`default_reaction`、`auto_hide`（分钟，只能是 60 / 1440 / 4320 / 10080）。建频道和 `PATCH /channels/{id}` 都能带；只有已经是论坛的频道才能改 `forum`，论坛不能是语音或公告频道。论坛本身不能直接发消息（`POST /channels/{forum}/messages` 返回 400），也不能建 webhook。
- 帖子 = 子频道：一个 `TextChannel`，带 `post`（`PostInfo`：`forum`、`title`、`tags`、`author`、`pinned`、`closed`、`answer`、`first_message`）。帖子**不进** `server.channels`、不进 Ready，客户端按需拉。
  - `GET /channels/{forum}/posts?sort=&tag=&query=&before=&limit=&hidden=`：帖子列表（按最后活动或创建时间倒序，带置顶、首条消息、作者、成员、每帖回复数 `replies`、翻页游标、被自动收起的数量）。自动收起不用定时任务，查询时按最后活动时间当场算。还没有首条消息的帖子不列出来。
  - `POST /channels/{forum}/posts`（要「发消息」，带附件还要「上传文件」）：`title`、`tags` 加上正文 `content` / `attachments`（至少一样，空白文字不算），服务器建帖子的同时把正文发成第一条消息并记成 `first_message`。没有正文返回 422 `EmptyMessage`，什么都不建；正文发不出去（太长、附件不对）就把刚建的帖子删掉再报错，不会留下看不见的空帖子。返回的帖子已经带 `first_message`。限流和发消息同一个桶（论坛的 `channels/<id>/post`）。
  - `PATCH /channels/{post}/post`：作者或有「管理消息」的人能改标题、标签、标答案（`answer` 必须是这个帖子里的非系统消息；`remove_answer` 取消）；置顶和关闭只有「管理消息」能改。`moderated` 标签只有「管理消息」能加减。答案消息被删时自动清掉 `answer`。
  - 删帖：作者或有「管理消息」的人。删论坛会连带删掉所有帖子。
  - 帖子只能改 `slowmode` / `nsfw`；建帖时复制论坛的慢速模式（每帖慢速白送，现有慢速按频道 id 算）。
- 权限：帖子不存权限，查询时一律按所属论坛算（`DatabasePermissionQuery` 和批量权限都会换成论坛）；给帖子设权限覆盖返回 400。取不到所属论坛（孤儿帖、查库出错）时按**没有任何权限**算，不会退回服务器默认权限。
- 帖子的第一条消息就是正文，不能单独删（单删、批量删都返回 400），要删就删整个帖子。作者改标题、标签、答案还要在论坛里有「发消息」（被禁言、论坛改成只读后改不了）。
- 事件：帖子的消息、输入中、`ChannelCreate/Update/Delete` 都发到**论坛的话题**上（`util/topic.rs` 用 LRU 缓存记「帖子 → 论坛」），所以看得见论坛的人自动收到，不用给每个帖子订阅。帖子有新消息时，论坛的 `last_message_id` 也会更新（未读用）。
- MongoDB 启动时幂等地建索引 `forum_posts_by_activity`（`post.forum` + `last_message_id`，部分索引），不是编号迁移，回滚旧镜像不受影响。
- 帖子**不发** `ChannelCreate`（老客户端会把它加进频道列表）。api 自己不发；但旧 events 收到帖子那条带 `post` 的 `ChannelUpdate` 时会把它改写成 `ChannelCreate` 发出去，新 events 不会。所以部署仍要先 events 后 api，回滚先 api 后 events，不要单独把 events 退回去；新客户端靠第一条消息发出后那条带 `post` 的 `ChannelUpdate`（发在论坛话题上）知道有新帖，自己去拉。老客户端和官方网页端：论坛是一个发不了消息的文字频道，帖子的消息和更新它们不认识、直接忽略。

## 3. 镜像构建

`.github/workflows/fork-images.yml` 在推送到 `custom`、打 `fork-v*` tag 或手动触发时，用 GitHub 自带机器构建 amd64 镜像：

- `ghcr.io/nyaasuki/stoat-api`（delta）
- `ghcr.io/nyaasuki/stoat-events`（bonfire）

标签：`latest`（custom）、`sha-<7 位提交>`、tag 名。其他服务（autumn、january、crond、pushd 等）继续用官方镜像，数据格式向后兼容（新增字段官方服务会忽略）。

部署时在 compose 里把 `api` 和 `events` 两个服务的 `image` 换成上面两个即可。第一次推送后，如果 GitHub 上这两个包是私有的，需要在包设置里改成 Public，服务器才能匿名拉取。

上游自己的 CI/发布流程（用的是上游的自建 runner 和密钥）已加上 `github.repository_owner == 'stoatchat'` 判断，在本分支不会运行。
上游的 `backport.yml`（`pull_request_target` 触发，给上游的 release 分支做回移）在 fork 里每次关闭 PR 都会启动失败，已直接删除。
各服务 Dockerfile 的 `FROM` 改为读取 `BASE_IMAGE` 构建参数（默认值仍是上游镜像），方便用自己的 base 镜像构建。

## 版本号

`crates/delta` 和 `crates/bonfire` 的版本写成 `<上游版本>-custom`（目前 `0.16.5-custom`），`GET /api/` 返回的就是这个值。
上游 `main` 不随发版改 `Cargo.toml`（一直是 0.16.0），所以由我们手动维护。注意 `main` 实际已包含 0.16.5 之后上游尚未发版的改动（例如动态限流、危险操作的 MFA 检查）。
同步上游后如果上游发了新版，把这两个版本号改成新的上游版本加 `-custom`。

## 同步上游

1. 先把 `main` 同步到上游：在 GitHub 仓库页面点 **Sync fork → Update branch**，或者本地：

   ```bash
   git remote add upstream https://github.com/stoatchat/stoatchat.git   # 只用于拉取，只需加一次
   git fetch upstream
   git push origin upstream/main:main                                    # main 只做快进，不提交别的东西
   ```

2. 再把 `main` 合并进 `custom`，走 PR 方便看冲突和 CI：

   ```bash
   git checkout -b sync/upstream-$(date +%Y%m%d) origin/custom
   git merge origin/main
   git push -u origin HEAD        # 然后开 PR：base 选 nyaasuki/stoatchat 的 custom
   ```

   开 PR 时注意 base 仓库要选 `nyaasuki/stoatchat`，GitHub 网页默认会选上游。

冲突一般只会出现在 `crates/core/models/src/v0/users.rs`、`crates/core/database/src/models/users/`、`crates/core/database/src/util/bridge/v0.rs` 和上面提到的 workflow 文件。
上游以后新增的 workflow 如果在 fork 里跑不起来，照着现有的做法给 job 加 `github.repository_owner == 'stoatchat'` 判断即可。
