# Echo_Neko Azalea Bot (Rust)

Minecraft bot「艾可 / Echo_Neko」based on [Azalea](https://github.com/azalea-rs/azalea) (Rust, GitHub main branch, Minecraft 26.4.1).

## Features

- Baritone-derived Azalea pathfinder (`goto`, `RadiusGoal`, ...)
- Auto login (AuthMeReloaded `/login`, `/register` not implemented here), auto-eat, auto-sleep
- Retaliate when hurt: chase & attack hostile mobs
- Mining tasks: `挖 <block> [count]` — accepts **any** block id (e.g. `poplar_log`, `cherry_leaves`, `minecraft:iron_ore`) or common Chinese names
- Explore task: `探索`
- Stop / status: `停止` / `状态`
- LLM agent (triggered only when a chat message contains「艾可」):
  - `mine`, `explore`, `stop`, `state`, `chat`, `done`
  - `drop` (throw items), `interact` (right-click block), `smelt` (furnace), `craft` (crafting table), `enchant` (enchanting table), `feed` (breed animals), `eat`, `sleep`
  - dedupes repeated chat, ignores non-JSON output
- **kill.ipc**: writes a `kill.ipc` file in the run directory (or `azalea-bot/kill.ipc` / next to the exe) → bot exits within 60 seconds (self-kill watchdog)

## Environment variables

| var | description |
|---|---|
| `MC_PASSWORD` | AuthMe password for `/login` |
| `LLM_API_KEY` | API key for the LLM endpoint (`https://axon.lowr.ink/v1/chat/completions`, `deepseek/deepseek-v4.1-flash`) |
| `TEST_CMD` | optional: `cmd1; cmd2` executed 2s after spawn (`llm:...` runs the LLM agent) |

## Build

Requires Rust **nightly** (see `rust-toolchain.toml`) and a MinGW toolchain (`x86_64-pc-windows-gnu` host target).

```powershell
cargo build --release
```

## Run

```powershell
$env:MC_PASSWORD="..."
$env:LLM_API_KEY="..."
.\target\debug\azalea-bot.exe
```

## Notes

- Server: 43.143.112.84:25565 (Paper 26.4.1) — mineflayer-era notes are in the private NoteWeb.
- To stop the bot gracefully create `kill.ipc` in cwd.
