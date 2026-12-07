# 私密房间机器人

用斜杠命令开只有几个人能看见的临时文字 / 语音频道，到时间自动关闭。用到本站服务端自加的接口（斜杠命令、仅你可见回复、按成员的频道权限），见 `developers/llm.md`。

## 命令

| 命令 | 在哪用 | 做什么 |
| --- | --- | --- |
| `/开房 成员:@某人 [成员2] [成员3] [时长] [语音:是] [名字]` | 服务器任意频道 | 建一个只有你、选的人和机器人能看到的频道，默认 1 小时后关闭 |
| `/加人 成员:@某人` | 房间里，开房的人 | 让某人也能看到 |
| `/请出 成员:@某人` | 房间里，开房的人 | 去掉某人的单独权限 |
| `/续时 时长` | 房间里，开房的人 | 延长关闭时间 |
| `/关房` | 房间里，开房的人 | 马上删掉房间 |
| `/房间` | 任意 | 看自己开着或被邀请的房间 |

规则：每人最多同时开 3 个，整个服务器最多 20 个；关闭前 5 分钟给房间里的人发「仅你可见」提醒。到期时间存在 `DATA_DIR/rooms.json`，机器人重启后马上补扫，停机期间到期的会被关掉；房间被人手动删掉时自动忘掉它。

注意：「请出」只是去掉这个人的单独权限。如果他有某个服务器身份组明确允许「查看频道」，还是看得到（上游的权限顺序，见文档）。

## 准备

1. 桌面客户端「设置 → 我的机器人」建一个机器人，复制令牌。
2. 加进服务器，给它一个身份组，权限要有：查看频道、发送消息、管理频道、管理权限（要放进分类还需要能改分类，也是「管理频道」）。
3. 想让房间出现在某个分类下，把分类 id 填进 `ROOM_CATEGORY`。

## 运行

```sh
BOT_TOKEN=令牌 node bot.mjs
```

环境变量：`BOT_TOKEN`（必填）、`API_URL`（默认 `https://chat2.nyaasuki.com/api`）、`WS_URL`（默认 `wss://chat2.nyaasuki.com/ws`）、`DATA_DIR`（默认 `./data`）、`ROOM_CATEGORY`（可选）。

## 放在服务器的 compose 里

`/root/stoat/roombot/` 放 `bot.mjs`，`/root/stoat/roombot.env` 写 `BOT_TOKEN=…`（不要提交、不要发聊天），`compose.override.yml` 加：

```yaml
  roombot:
    image: node:22-alpine
    restart: unless-stopped
    command: ["node", "/app/bot.mjs"]
    working_dir: /app
    env_file: ./roombot.env
    environment:
      API_URL: http://api:14702
      WS_URL: ws://events:14703
      DATA_DIR: /data
    volumes:
      - ./roombot:/app:ro
      - ./roombot-data:/data
    mem_limit: 128m
    depends_on: [api, events]
```

在容器网络里直接连 api / events，不绕公网（端口以服务器上的 compose 为准）。
