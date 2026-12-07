# developers/

机器人 API 对接文档，挂在 https://chat2.nyaasuki.com/developers/ 下，免登录可读。

| 文件 | 线上地址 | 给谁看 |
| --- | --- | --- |
| `index.html` | `/developers/` | 人：中文教程，自带样式，没有外部依赖 |
| `llm.md` | `/developers/llm.md` | agent：纯文本，字段、路由、错误码精确写全 |
| `llms.txt` | `/llms.txt`（站点根目录） | agent：入口，指向上面两份 |

改服务端接口时同一个 PR 里一起改这两份文档（`[custom]` / 「本站」标记的是我们自己加的功能）。

## 部署

服务器上把这个目录拷到 `/root/stoat/developers/`，Caddy 挂成静态文件：

```caddyfile
redir /developers /developers/ 308
handle_path /developers/* {
	root * /srv/developers
	file_server
}
handle /llms.txt {
	root * /srv/developers
	file_server
}
```

`compose.override.yml` 里给 caddy 加一个只读挂载 `./developers:/srv/developers:ro`。`.md` 和 `.txt` 要以 `text/plain; charset=utf-8` 返回（Caddy 默认 `.md` 是 `text/markdown`，也可以）。
