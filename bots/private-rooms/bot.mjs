// 私密房间机器人（本站自用）：用斜杠命令开只有几个人能看见的临时文字 / 语音频道，到时间自动关闭。
// Node.js 22+，没有依赖。用到本站服务端自加的接口：斜杠命令、仅你可见回复、按成员的频道权限。
// 环境变量：BOT_TOKEN（必填）、API_URL、WS_URL、DATA_DIR（存到期时间，默认 ./data）、ROOM_CATEGORY（可选，新房间放进这个分类）
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises'
import path from 'node:path'

const TOKEN = process.env.BOT_TOKEN
const API = (process.env.API_URL || 'https://chat2.nyaasuki.com/api').replace(/\/$/, '')
const WS = process.env.WS_URL || 'wss://chat2.nyaasuki.com/ws'
const DATA = process.env.DATA_DIR || './data'
const CATEGORY = process.env.ROOM_CATEGORY || ''
if (!TOKEN) { console.error('缺少 BOT_TOKEN'); process.exit(1) }

const P = { ManageChannel: 1, ViewChannel: 2 ** 20, ManagePermissions: 4 }
const MAX_PER_USER = 3
const MAX_ROOMS = 20
const WARN_MS = 5 * 60_000
/** 续时最多续到从现在起 3 天，免得变成永久房间 */
const MAX_LEFT_MS = 3 * 1440 * 60_000
const DURATIONS = [{ name: '30 分钟', value: 30 }, { name: '1 小时', value: 60 }, { name: '3 小时', value: 180 }, { name: '1 天', value: 1440 }]

const COMMANDS = [
  { name: '开房', description: '开一个只有你们能看见的临时频道，到时间自动关闭', options: [
    { name: '成员', description: '还有谁能进', type: 'user', required: true },
    { name: '成员2', description: '再加一个人', type: 'user' },
    { name: '成员3', description: '再加一个人', type: 'user' },
    { name: '时长', description: '多久以后关闭，默认 1 小时', type: 'integer', choices: DURATIONS },
    { name: '语音', description: '开语音频道（默认文字频道）', type: 'boolean' },
    { name: '名字', description: '频道名字，默认「私密房间」', type: 'string' }] },
  { name: '加人', description: '在房间里用：让某人也能进这个房间', options: [{ name: '成员', description: '谁', type: 'user', required: true }] },
  { name: '请出', description: '在房间里用：让某人看不到这个房间', options: [{ name: '成员', description: '谁', type: 'user', required: true }] },
  { name: '续时', description: '在房间里用：延长关闭时间', options: [{ name: '时长', description: '再加多久', type: 'integer', required: true, choices: DURATIONS }] },
  { name: '关房', description: '在房间里用：马上关掉这个房间' },
  { name: '房间', description: '看看你开着的房间和到期时间' },
]

/* ---------- HTTP ---------- */
async function api(method, p, body) {
  for (let i = 0; ; i++) {
    const r = await fetch(API + p, { signal: AbortSignal.timeout(15_000), method, headers: { 'X-Bot-Token': TOKEN, ...(body ? { 'Content-Type': 'application/json' } : {}) }, body: body && JSON.stringify(body) })
    const text = r.status === 204 ? '' : await r.text()
    const data = text ? JSON.parse(text) : null
    if (r.status === 429 && i < 3) { await sleep((data?.retry_after ?? 1000) + 100); continue }
    if (!r.ok) throw Object.assign(new Error(`${method} ${p} → ${r.status} ${data?.type ?? ''}`), { status: r.status, data })
    return data
  }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const reply = (e, content) => api('POST', `/channels/${e.channel}/ephemeral`, { interaction: e.id, content }).catch((err) => console.error('回复失败', err.message))
const notify = (channel, user, content) => api('POST', `/channels/${channel}/ephemeral`, { user, content }).catch(() => {})

/* ---------- 房间记录（到期时间存盘，重启后补扫） ---------- */
const FILE = path.join(DATA, 'rooms.json')
let rooms = {} // 频道 id → { server, owner, members: [], expires, warned }
async function load() {
  // 只有「还没有这个文件」当成空的；读不了或坏了就停下，免得把记录覆盖成空、房间再也没人关
  let text
  try { text = await readFile(FILE, 'utf8') } catch (e) {
    if (e.code === 'ENOENT') { rooms = {}; return }
    throw e
  }
  rooms = JSON.parse(text)
}
let saving = Promise.resolve()
/** 依次写盘；返回这一次的结果（失败会抛出），后面的写盘不受影响 */
function save() {
  const p = saving.then(async () => {
    await mkdir(DATA, { recursive: true })
    await writeFile(FILE + '.tmp', JSON.stringify(rooms, null, 1))
    await rename(FILE + '.tmp', FILE)
  })
  saving = p.catch(() => {})
  return p
}
const trySave = () => save().catch((e) => console.error('存盘失败', e.message))
/** 正在开的房间（还没记下来）也算名额，免得连发几条 /开房 超过上限 */
const opening = new Map() // 用户 → 正在开的个数
let openingTotal = 0

/* ---------- 命令 ---------- */
let me
const opt = (e, n) => e.options.find((o) => o.name === n)?.value
const when = (t) => new Date(t).toLocaleString('zh-CN', { timeZone: 'Asia/Shanghai', month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })
const mins = (m) => (m % 1440 === 0 ? `${m / 1440} 天` : m % 60 === 0 ? `${m / 60} 小时` : `${m} 分钟`)

async function handle(e) {
  if (!e.server) return reply(e, '这个命令只能在服务器里用。')
  const room = rooms[e.channel]
  switch (e.command) {
    case '开房': {
      const uid = e.user._id
      const mine = Object.values(rooms).filter((r) => r.owner === uid).length + (opening.get(uid) ?? 0)
      if (mine >= MAX_PER_USER) return reply(e, `你已经开着 ${mine} 个房间了，先关掉一个（在房间里用 /关房）。`)
      if (Object.keys(rooms).length + openingTotal >= MAX_ROOMS) return reply(e, '服务器里的临时房间太多了，等一会儿再开。')
      // 先占名额，下面有网络请求，结束时（成功或失败）退回
      opening.set(uid, (opening.get(uid) ?? 0) + 1); openingTotal++
      try { return await openRoom(e) } finally {
        openingTotal--
        const n = (opening.get(uid) ?? 1) - 1
        if (n > 0) opening.set(uid, n); else opening.delete(uid)
      }
    }
    case '房间': {
      const mine = Object.entries(rooms).filter(([, r]) => r.owner === e.user._id || r.members.includes(e.user._id))
      return reply(e, mine.length ? mine.map(([id, r]) => `- <#${id}>：${r.owner === e.user._id ? '你开的' : `<@${r.owner}> 开的`}，${when(r.expires)} 关闭`).join('\n') : '你现在没有临时房间。用 /开房 开一个。')
    }
  }
  return roomCommand(e, room)
}

async function openRoom(e) {
      const members = [...new Set(['成员', '成员2', '成员3'].map((n) => opt(e, n)).filter(Boolean))].filter((id) => id !== e.user._id)
      const minutes = opt(e, '时长') ?? 60
      const voice = !!opt(e, '语音')
      const name = String(opt(e, '名字') ?? '私密房间').slice(0, 32)
      const view = { allow: P.ViewChannel, deny: 0 }
      const users = Object.fromEntries([e.user._id, ...members].map((id) => [id, view]))
      // 机器人自己也要能看到，不然服务器不让建（也没法之后关掉）
      users[me._id] = view
      let ch
      try {
        ch = await api('POST', `/servers/${e.server}/channels`, { type: voice ? 'Voice' : 'Text', name, default_permissions: { allow: 0, deny: P.ViewChannel }, user_permissions: users })
      } catch (err) {
        console.error(err.message)
        const t = err.data?.type
        return reply(e, t === 'MissingPermission' ? '机器人缺权限：需要「管理频道」和「管理权限」，请管理员给机器人的身份组加上。'
          : t === 'UnknownUser' ? '选的成员里有人不在这个服务器。' : `没开成：${t ?? err.status}`)
      }
      rooms[ch._id] = { server: e.server, owner: e.user._id, members, expires: Date.now() + minutes * 60_000, warned: false }
      try { await save() } catch (err) {
        // 记不下来就不留这个房间：重启后没人知道要关它
        console.error('存盘失败，撤掉刚开的房间', err.message)
        delete rooms[ch._id]
        await api('DELETE', `/channels/${ch._id}`).catch((x) => console.error('撤掉房间也失败了', ch._id, x.message))
        return reply(e, '没开成：机器人存不了到期时间（磁盘有问题），请告诉管理员。')
      }
      if (CATEGORY) await addToCategory(e.server, ch._id).catch((err) => console.error('放进分类失败', err.message))
      const who = members.length ? members.map((id) => `<@${id}>`).join('、') + ' 和你' : '只有你'
      await reply(e, `开好了：<#${ch._id}>。${who}能看到，${mins(minutes)}后（${when(rooms[ch._id].expires)}）自动关闭。\n在房间里可以用 /加人、/请出、/续时、/关房。`)
      for (const id of members) await notify(ch._id, id, `<@${e.user._id}> 邀请你进了这个私密房间，${when(rooms[ch._id].expires)} 自动关闭。`)
}

async function roomCommand(e, room) {
  // 下面的只能在房间里用，而且只有开房的人能用（服务器只保证参数合法，谁能做什么要机器人自己管）
  if (!room) return reply(e, '这个命令要在 /开房 开出来的房间里用。')
  if (room.owner !== e.user._id) return reply(e, '只有开这个房间的人能这样做。')
  switch (e.command) {
    case '加人': {
      const id = opt(e, '成员')
      if (id === me._id || id === room.owner) return reply(e, '不用加，已经在了。')
      await api('PUT', `/channels/${e.channel}/permissions/users/${id}`, { permissions: { allow: P.ViewChannel, deny: 0 } })
      if (!room.members.includes(id)) room.members.push(id)
      await trySave()
      await notify(e.channel, id, `<@${e.user._id}> 把你加进了这个私密房间，${when(room.expires)} 自动关闭。`)
      return reply(e, `好了，<@${id}> 现在能看到这里。`)
    }
    case '请出': {
      const id = opt(e, '成员')
      if (id === me._id) return reply(e, '机器人得留着，不然没法按时关房。想关就用 /关房。')
      if (id === room.owner) return reply(e, '不能请出自己。想关就用 /关房。')
      await api('DELETE', `/channels/${e.channel}/permissions/users/${id}`)
      room.members = room.members.filter((x) => x !== id)
      await trySave()
      // 有的人靠身份组（比如管理员）本来就能看到所有频道，请出只是去掉单独给的权限
      return reply(e, `好了，去掉了 <@${id}> 进这个房间的权限；在语音里的话也会被移出。（靠身份组能看所有频道的人还是看得到。）`)
    }
    case '续时': {
      const now = Date.now()
      if (room.expires - now >= MAX_LEFT_MS) return reply(e, `最多续到 3 天后，现在已经是 ${when(room.expires)} 关闭了。`)
      room.expires = Math.min(Math.max(room.expires, now) + opt(e, '时长') * 60_000, now + MAX_LEFT_MS)
      room.warned = false
      await trySave()
      return reply(e, `延长了，现在 ${when(room.expires)} 关闭。`)
    }
    case '关房': {
      await reply(e, '这就关掉。')
      if (!(await close(e.channel))) await reply(e, '没关掉：机器人可能被去掉了「管理频道」权限，请管理员看看。机器人会接着重试。')
      return
    }
  }
}

async function addToCategory(server, channel) {
  const s = await api('GET', `/servers/${server}`)
  const categories = (s.categories ?? []).map((c) => (c.id === CATEGORY ? { ...c, channels: [...c.channels, channel] } : c))
  if (!categories.some((c) => c.id === CATEGORY)) throw new Error('没有这个分类 ' + CATEGORY)
  await api('PATCH', `/servers/${server}`, { categories })
}

/** 关掉房间；关不掉返回 false（下一轮会再试，第一次失败时告诉开房的人） */
async function close(channel) {
  try { await api('DELETE', `/channels/${channel}`) } catch (err) {
    if (err.status !== 404) {
      console.error('关房失败', channel, err.message)
      const r = rooms[channel]
      if (r && !r.closeFailed) {
        r.closeFailed = true
        await trySave()
        await notify(channel, r.owner, '这个房间到时间了，但机器人关不掉（可能没有「管理频道」权限了）。请管理员看看，或者手动删掉这个频道。')
      }
      return false
    }
  }
  delete rooms[channel]
  await trySave()
  return true
}

/* ---------- 到期检查：提前 5 分钟提醒，到点关掉 ---------- */
async function tick() {
  const now = Date.now()
  for (const [id, r] of Object.entries(rooms)) {
    if (r.expires <= now) { console.log('到期关闭', id); await close(id); continue }
    if (!r.warned && r.expires - now <= WARN_MS) {
      r.warned = true
      await trySave()
      for (const u of [r.owner, ...r.members]) await notify(id, u, `这个房间 ${when(r.expires)} 关闭，要多待一会儿请开房的人用 /续时。`)
    }
  }
}

/* ---------- WebSocket ---------- */
function connect(wait = 1000) {
  const ws = new WebSocket(`${WS}?version=1&format=json`)
  let beat, alive = true, done = false
  // 断了就重连；心跳没回应时不等 close（连接死掉时可能很久才触发），直接换一条
  const again = () => {
    if (done) return
    done = true
    clearInterval(beat)
    // 摘掉旧连接的处理：换了新连接后，旧连接迟到的消息不再处理（免得同一个命令跑两次）
    ws.onmessage = ws.onclose = ws.onopen = null
    try { ws.close() } catch { /* 已经关了 */ }
    setTimeout(() => connect(Math.min(wait * 2, 60_000)), wait)
  }
  ws.onopen = () => {
    wait = 1000
    ws.send(JSON.stringify({ type: 'Authenticate', token: TOKEN }))
    beat = setInterval(() => {
      if (!alive) { console.error('心跳没回应，重连'); return again() }
      alive = false
      ws.send(JSON.stringify({ type: 'Ping', data: Date.now() }))
    }, 20_000)
  }
  ws.onclose = again
  ws.onerror = () => {}
  ws.onmessage = ({ data }) => {
    const ev = JSON.parse(data)
    for (const e of ev.type === 'Bulk' ? ev.v : [ev]) {
      if (e.type === 'Pong') alive = true
      else if (e.type === 'Ready') console.log('已连上')
      else if (e.type === 'CommandInvoke') handle(e).catch((err) => { console.error(err.message); reply(e, '出错了，过一会儿再试。') })
      // 房间被人手动删了：不用再管
      else if (e.type === 'ChannelDelete' && rooms[e.id]) { delete rooms[e.id]; trySave() }
    }
  }
}

await load()
me = await api('GET', '/users/@me')
await api('PUT', `/bots/${me._id}/commands`, { commands: COMMANDS })
console.log(`${me.username} 登记了 ${COMMANDS.length} 个命令，记着 ${Object.keys(rooms).length} 个房间`)
// 启动时先补扫一遍（停机期间到期的马上关）
await tick()
setInterval(() => tick().catch((e) => console.error(e.message)), 30_000)
connect()
