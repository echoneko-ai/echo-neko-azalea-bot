# Echo_Neko Azalea Bot (Rust)

Minecraft bot 「艾可 / Echo_Neko」 based on [Azalea](https://github.com/azalea-rs/azalea) (Rust, GitHub main branch, Minecraft 26.4.1).

## Features

- Baritone-derived Azalea pathfinder (`goto`, `RadiusGoal`, ...)
- Auto login (AuthMeReloaded `/login`), auto-eat, auto-sleep, auto armor, auto tool
- Defense: retaliate when hurt / flee at low health or from creepers, attack nearby hostile mobs
- Auto respawn: after death, sends `PerformRespawn` ~1.2s later (also Azalea's built-in AutoRespawnPlugin)
- Mining tasks: `挖 <block> [count]` — accepts **any** block id (e.g. `poplar_log`, `cherry_leaves`, `minecraft:iron_ore`) or common Chinese names
- Explore task: `探索`
- LLM agent (triggered when a chat message contains 「艾可」):
  - `mine`, `goto`, `explore`, `stop`, `state`, `inventory`, `equip`, `attack`
  - `drop`, `interact`, `smelt`, `craft`, `enchant`, `feed`, `eat`, `sleep`, `chat`, `done`
  - dedupes repeated chat, ignores non-JSON output
- **kill.ipc**: create a `kill.ipc` file in the run directory (or `azalea-bot/kill.ipc` / next to the exe) → bot exits within 60 seconds (self-kill watchdog)
- Owner whitelist (`MC_OWNERS`) for who may command the bot

## Environment variables

| variable | description |
|---|---|
| `MC_SERVER` | server address (default `43.143.112.84:25565`) |
| `MC_PASSWORD` | AuthMe password for `/login` |
| `LLM_API_KEY` | API key for the LLM endpoint (`https://axon.lowr.ink/v1/chat/completions`, `deepseek/deepseek-v4.1-flash`) |
| `MC_OWNERS` | **Comma-separated player names allowed to command the bot**, e.g. `rainyxin,MikuHello` |
| `AUTO_GOAL_SECS` | optional, off by default: let the LLM act on its own while idle every N seconds |
| `TEST_CMD` | optional: `cmd1; cmd2` executed 2s after spawn (`llm:...` runs the LLM agent) |

## MC_OWNERS — who may command the bot

`MC_OWNERS` is a comma-separated list of Minecraft player names:

```powershell
$env:MC_OWNERS="rainyxin,MikuHello"
```

- If `MC_OWNERS` is **set (non-empty)**: only players in that list can use chat commands and trigger the LLM. Chat from other players is ignored.
- If `MC_OWNERS` is **empty/unset**: everyone may use chat commands / LLM, but **trusted actions like `drop` are disabled** (the LLM can still chat).
- `drop` requires either `MC_OWNERS` to be set (trusted session) or `TEST_CMD`.

## Chat commands (exact match)

You can prefix with 「艾可」 and some punctuation (e.g. `艾可 状态！`); matching is exact after stripping:

| command | description |
|---|---|
| `停止` / `停下` / `取消` / `stop` | stop current task (pathfinding, mining, exploring, ...) |
| `状态` / `state` / `血量` | show position / health / food / time / current task |
| `自动吃` / `自动吃开` / `自动吃关` | toggle auto-eat |
| `自动睡` / `自动睡开` / `自动睡关` | toggle auto-sleep |
| `吃东西` / `吃饭` / `eat` | eat now |
| `睡觉` / `sleep` | go to the nearest bed and sleep |
| `探索` / `explore` | explore to a random nearby point |
| `挖 <block> [count]` / `mine <block> [count]` | mine `count` (default 32) blocks of `block`; `block` can be any block id or a common Chinese name (e.g. `挖 poplar_log 8`, `挖 石头 16`) |

Any other message containing 「艾可」 goes to the LLM agent (up to 16 steps).

## LLM actions

The LLM outputs a single JSON line: `{"action":"<name>","args":{...},"chat":"optional"}`

| action | args | description |
|---|---|---|
| `mine` | `block`, `count?` | mine blocks (any block id or Chinese name) |
| `goto` | `x`, `z` | walk to coordinates |
| `explore` | – | explore |
| `stop` | – | stop current task |
| `state` | – | query status |
| `inventory` | – | query inventory |
| `equip` | `token` | hold the specified item |
| `attack` | – | attack nearest hostile mob |
| `drop` | `token`, `count?` | throw items (`token` exact item id, `count=0` throws all of that item; requires owners/trusted) |
| `interact` | `block` or `x,y,z` | right-click a block (lever, door, button, ...) |
| `smelt` | `token`, `count?` | smelt in the nearest furnace |
| `craft` | `token` | craft once at the nearest crafting table |
| `enchant` | `token` | enchant at the nearest enchanting table |
| `feed` | – | feed two nearby animals for breeding |
| `chestlist` (alias `chest`) | – | list every slot of the nearest chest (slot # → item) |
| `chesttake` | `slot`, `count?` | take items from the specified chest slot (`count=0` = whole stack) |
| `chestput` | `slot`, `token`, `count?` | put items into the specified chest slot (`count=0` = whole stack) |
| `eat` | – | eat something |
| `sleep` | – | sleep in a nearby bed |
| `chat` | `text` | say something in game chat |
| `done` | `chat?` | finish the task |

## Build

Requires Rust **nightly** (see `rust-toolchain.toml`) and a MinGW toolchain (`x86_64-pc-windows-gnu` host target).

```powershell
cargo build --release
```

## Run

```powershell
$env:MC_PASSWORD="..."
$env:LLM_API_KEY="..."
$env:MC_OWNERS="rainyxin,MikuHello"
.\target\debug\azalea-bot.exe
```

## Notes

- Server: 43.143.112.84:25565 (Paper 26.4.1)
- To stop the bot gracefully create `kill.ipc` in the working directory.
