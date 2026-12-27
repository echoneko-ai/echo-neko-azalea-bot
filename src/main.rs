use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use azalea::block::BlockStates;
use azalea::ecs::entity::Entity;
use azalea::ecs::query::Without;
use azalea::entity::metadata::{Health, Player, SleepingPos};
use azalea::pathfinder::goals::{RadiusGoal, XZGoal};
use azalea::prelude::*;
use azalea::protocol::packets::game::{ClientboundGamePacket, ServerboundContainerButtonClick};
use azalea::registry::builtin::{EntityKind, ItemKind};
use azalea::registry::data::WorldClock;
use azalea::registry::item::components::Food;
use azalea::BlockPos;
use serde_json::{json, Value};

const SERVER: &str = "43.143.112.84:25565";
const USERNAME: &str = "Echo_Neko";
fn env_password() -> String { std::env::var("MC_PASSWORD").unwrap_or_default() }

#[tokio::main]
async fn main() -> AppExit {
    let _ = rustls::crypto::ring::default_provider().install_default();
    // kill.ipc 自杀看门狗：每 60 秒检查一次，发现 kill.ipc 就自行退出
    tokio::spawn(async {
        loop {
            let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
            let mut found: Option<std::path::PathBuf> = None;
            let mut cands: Vec<std::path::PathBuf> = vec![
                std::path::PathBuf::from("kill.ipc"),
                std::path::PathBuf::from("azalea-bot/kill.ipc"),
            ];
            if let Some(d) = &exe_dir { cands.push(d.join("kill.ipc")); }
            for c in cands {
                if c.exists() { found = Some(c); break; }
            }
            if let Some(f) = found {
                println!("[killipc] found {} → exiting", f.display());
                let _ = std::fs::remove_file(&f);
                std::process::exit(0);
            }
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        }
    });
    let account = Account::offline(USERNAME);
    println!("[boot] connecting to {SERVER} as {USERNAME} ...");
    ClientBuilder::new()
        .set_handler(handle)
        .start(account, SERVER)
        .await
}

#[derive(Clone)]
pub struct Ctl {
    /// bump 一下 = 取消所有进行中的任务
    pub generation: Arc<AtomicU64>,
    pub task: Arc<Mutex<Option<String>>>,
    pub retaliating: Arc<AtomicBool>,
    pub time_of_day: Arc<AtomicI64>,
    pub auto_eat: Arc<AtomicBool>,
    pub auto_sleep: Arc<AtomicBool>,
    pub eating: Arc<AtomicBool>,
    pub sleep_next_try: Arc<AtomicI64>,
    pub chat_hist: Arc<Mutex<Vec<String>>>,
}
impl Default for Ctl {
    fn default() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            task: Arc::new(Mutex::new(None)),
            retaliating: Arc::new(AtomicBool::new(false)),
            time_of_day: Arc::new(AtomicI64::new(0)),
            auto_eat: Arc::new(AtomicBool::new(true)),
            auto_sleep: Arc::new(AtomicBool::new(true)),
            eating: Arc::new(AtomicBool::new(false)),
            sleep_next_try: Arc::new(AtomicI64::new(0)),
            chat_hist: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[derive(Clone, Component, Default)]
pub struct State {
    pub ctl: Ctl,
    pub prev_hp: Arc<Mutex<f32>>,
}

fn new_gen(ctl: &Ctl) -> u64 {
    let g = ctl.generation.fetch_add(1, Ordering::SeqCst) + 1;
    *ctl.task.lock().unwrap() = None;
    g
}
fn canceled(ctl: &Ctl, my_gen: u64) -> bool {
    ctl.generation.load(Ordering::SeqCst) != my_gen
}

async fn handle(bot: Client, event: Event, state: State) -> eyre::Result<()> {
    match event {
        Event::Spawn => {
            println!("[spawn] joined world, sending /login ...");
            bot.chat(format!("/login {}", env_password()));
            *state.prev_hp.lock().unwrap() = 20.0;
            if let Ok(cmd) = std::env::var("TEST_CMD") {
                let parts: Vec<String> = cmd
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !parts.is_empty() {
                    let b2 = bot.clone();
                    let st2 = state.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(2000)).await;
                        for (i, p) in parts.into_iter().enumerate() {
                            if i > 0 {
                                tokio::time::sleep(std::time::Duration::from_millis(4500)).await;
                            }
                            println!("[testcmd] {p}");
                            if let Some(rest) = p.strip_prefix("llm:") {
                                llm_agent(b2.clone(), st2.clone(), "tester".to_string(), rest.to_string()).await;
                            } else {
                                handle_chat(b2.clone(), st2.clone(), p);
                            }
                        }
                    });
                }
            }
        }
        Event::Chat(m) => {
            let content = m.content();
            match m.sender() {
                Some(sender) => {
                    if sender == bot.username() {
                        return Ok(());
                    }
                    println!("<{sender}> {content}");
                    {
                        let mut h = state.ctl.chat_hist.lock().unwrap();
                        h.push(format!("<{sender}> {content}"));
                        if h.len() > 20 {
                            let n = h.len() - 20;
                            h.drain(0..n);
                        }
                    }
                    let handled = handle_chat(bot.clone(), state.clone(), content.clone());
                    if !handled {
                        if content.contains("艾可") {
                            let b2 = bot.clone();
                            let st2 = state.clone();
                            tokio::spawn(async move {
                                llm_agent(b2, st2, sender, content).await;
                            });
                        }
                    }
                }
                None => println!("[chat/system] {content}"),
            }
        }
        Event::Tick => {
            let hp = bot.health().unwrap_or(20.0);
            let dropped = {
                let mut prev = state.prev_hp.lock().unwrap();
                let d = *prev - hp >= 0.5 && hp > 0.0;
                *prev = hp;
                d
            };
            auto_eat_tick(&bot, &state);
            auto_sleep_tick(&bot, &state);
            if dropped {
                retaliate_check(bot, state);
            }
        }
        Event::Packet(p) => {
            if let ClientboundGamePacket::SetTime(pkt) = &*p {
                let ticks = pkt
                    .clock_updates
                    .get(&WorldClock::Overworld)
                    .map(|c| c.total_ticks as i64)
                    .unwrap_or(pkt.game_time as i64);
                state
                    .ctl
                    .time_of_day
                    .store(ticks.rem_euclid(24000), Ordering::SeqCst);
            }
        }
        Event::Death(_) => println!("[death] died"),
        Event::Disconnect(_) => println!("[disconnect]"),
        _ => {}
    }
    Ok(())
}

fn handle_chat(bot: Client, state: State, content: String) -> bool {
    let text = content.trim().to_string();
    let lower = text.to_lowercase();

    // --- stop ---
    if lower == "stop" || lower.contains("停止") || lower.contains("停下") || lower.contains("取消") {
        let g = new_gen(&state.ctl);
        bot.force_stop_pathfinding();
        state.ctl.retaliating.store(false, Ordering::SeqCst);
        bot.chat("好喵，停下啦~");
        println!("[ctl] stopped (gen={g})");
        return true;
    }
    // --- state ---
    if lower.contains("状态") || lower == "state" || lower.contains("血量") {
        let pos = bot.position().unwrap_or(azalea::Vec3::ZERO);
        let hp = bot.health().unwrap_or(-1.0);
        let food = bot.hunger().map(|h| h.food).unwrap_or(0);
        let tod = state.ctl.time_of_day.load(Ordering::SeqCst);
        let task = state
            .ctl
            .task
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "闲逛".to_string());
        bot.chat(format!(
            "位置 ({:.1},{:.1},{:.1}) 血量 {:.1} 食物 {} 时间 {} 任务: {}",
            pos.x, pos.y, pos.z, hp, food, tod, task
        ));
        return true;
    }
    // --- auto eat toggle ---
    if lower.contains("自动吃") {
        if lower.contains("开") {
            state.ctl.auto_eat.store(true, Ordering::SeqCst);
        } else if lower.contains("关") {
            state.ctl.auto_eat.store(false, Ordering::SeqCst);
        } else {
            let n = !state.ctl.auto_eat.load(Ordering::SeqCst);
            state.ctl.auto_eat.store(n, Ordering::SeqCst);
        }
        let on = state.ctl.auto_eat.load(Ordering::SeqCst);
        bot.chat(format!("自动吃: {}", if on { "开" } else { "关" }));
        println!("[autoeat] toggled -> {on}");
        return true;
    }
    // --- auto sleep toggle ---
    if lower.contains("自动睡") {
        if lower.contains("开") {
            state.ctl.auto_sleep.store(true, Ordering::SeqCst);
        } else if lower.contains("关") {
            state.ctl.auto_sleep.store(false, Ordering::SeqCst);
        } else {
            let n = !state.ctl.auto_sleep.load(Ordering::SeqCst);
            state.ctl.auto_sleep.store(n, Ordering::SeqCst);
        }
        let on = state.ctl.auto_sleep.load(Ordering::SeqCst);
        bot.chat(format!("自动睡: {}", if on { "开" } else { "关" }));
        println!("[autosleep] toggled -> {on}");
        return true;
    }
    // --- manual eat ---
    if lower == "eat" || lower == "吃东西" || lower == "吃饭" {
        try_eat_now(&bot, &state);
        return true;
    }
    // --- manual sleep ---
    if lower == "sleep" || lower == "睡觉" {
        let t = state.ctl.time_of_day.load(Ordering::SeqCst);
        spawn_sleep_attempt(bot.clone(), state.clone(), t);
        return true;
    }
    // --- mining ---
    if let Some((kind, count)) = parse_mine_command(&text) {
        let g = new_gen(&state.ctl);
        *state.ctl.task.lock().unwrap() = Some(format!("挖 {kind:?} x{count}"));
        let b = bot.clone();
        let ctl = state.ctl.clone();
        tokio::spawn(async move {
            mining_task(b, ctl, g, kind, count).await;
        });
        bot.chat(format!("好喵 开始挖 {kind:?} x{count}"));
        return true;
    }
    // --- explore ---
    if lower.contains("探索") || lower.contains("explore") {
        let g = new_gen(&state.ctl);
        *state.ctl.task.lock().unwrap() = Some("探索".to_string());
        let b = bot.clone();
        let ctl = state.ctl.clone();
        tokio::spawn(async move {
            explore_task(b, ctl, g).await;
        });
        bot.chat("本喵去探索啦喵~");
        return true;
    }
    false
}

fn parse_mine_command(text: &str) -> Option<(BlockKind, u32)> {
    let s = text.trim();
    let after = if let Some(j) = s.find('挖') {
        &s[j + '挖'.len_utf8()..]
    } else if let Some(rest) = s.strip_prefix("mine") {
        rest
    } else {
        return None;
    };
    let mut parts = after.split_whitespace();
    let name = parts.next()?;
    let count = parts
        .next()
        .and_then(|c| c.parse::<u32>().ok())
        .unwrap_or(32);
    let kind = block_kind_for(name)?;
    Some((kind, count.max(1)))
}

fn block_kind_for(name: &str) -> Option<BlockKind> {
    use BlockKind::*;
    let n = name.trim().to_lowercase();
    Some(match n.as_str() {
        "石头" | "stone" => Stone,
        "圆石" | "cobblestone" => Cobblestone,
        "深板岩" | "deepslate" => Deepslate,
        "泥土" | "dirt" => Dirt,
        "沙子" | "sand" => Sand,
        "沙砾" | "砾石" | "gravel" => Gravel,
        "铁矿" | "铁矿石" | "iron" | "iron_ore" => IronOre,
        "深板岩铁矿" | "deepslate_iron_ore" => DeepslateIronOre,
        "煤矿" | "煤" | "coal" | "coal_ore" => CoalOre,
        "钻石矿" | "钻石" | "diamond" | "diamond_ore" => DiamondOre,
        "金矿" | "金" | "gold" | "gold_ore" => GoldOre,
        "绿宝石矿" | "emerald_ore" => EmeraldOre,
        "红石矿" | "redstone_ore" => RedstoneOre,
        "青金石矿" | "lapis_ore" => LapisOre,
        "铜矿" | "copper_ore" => CopperOre,
        "原木" | "木头" | "橡木" | "oak_log" => OakLog,
        "白桦" | "白桦原木" | "birch_log" => BirchLog,
        "云杉" | "云杉原木" | "spruce_log" => SpruceLog,
        "樱花木" | "cherry_log" => CherryLog,
        "白杨木" | "poplar_log" => PoplarLog,
        "黑曜石" | "obsidian" => Obsidian,
        "下界岩" | "netherrack" => Netherrack,
        "黏土" | "粘土" | "clay" => Clay,
        _ => {
            // 任意方块 id（含 26.4.1 新方块），例如 poplar_log / minecraft:cherry_leaves
            let raw = n.strip_prefix("minecraft:").unwrap_or(n.as_str());
            return raw.parse::<BlockKind>().ok();
        }
    })
}

async fn mining_task(bot: Client, ctl: Ctl, my_gen: u64, kind: BlockKind, count: u32) {
    println!("[mine] start {kind:?} x{count}");
    let mut done: u32 = 0;
    let mut last: Option<BlockPos> = None;
    let mut same = 0;
    while done < count && !canceled(&ctl, my_gen) {
        let pos = match bot.find_block(kind) {
            Ok(Some(p)) => p,
            Ok(None) => {
                println!("[mine] no more {kind:?} nearby");
                bot.chat(format!("附近没有更多 {kind:?} 了喵~"));
                break;
            }
            Err(e) => {
                println!("[mine] find_block err: {e:?}");
                break;
            }
        };
        if Some(pos) == last {
            same += 1;
            if same >= 3 {
                println!("[mine] stuck at {pos:?}");
                break;
            }
        } else {
            same = 0;
            last = Some(pos);
        }
        bot.goto(RadiusGoal::new(pos, 3.0)).await;
        if canceled(&ctl, my_gen) {
            break;
        }
        println!("[mine] digging {pos:?} ({done}/{count})");
        bot.mine(pos).await;
        done += 1;
    }
    if canceled(&ctl, my_gen) {
        println!("[mine] canceled at {done}/{count}");
    } else {
        println!("[mine] done {done}/{count}");
        bot.chat(format!("挖完啦~ {kind:?} x{done}"));
        *ctl.task.lock().unwrap() = None;
    }
}

async fn explore_task(bot: Client, ctl: Ctl, my_gen: u64) {
    let pos = match bot.block_pos() {
        Ok(p) => p,
        Err(e) => {
            println!("[explore] no pos: {e:?}");
            return;
        }
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let ang = (nanos % 3600) as f64 / 3600.0 * std::f64::consts::TAU;
    let dist = 40 + (nanos % 60) as i32;
    let tx = pos.x + (ang.cos() * dist as f64) as i32;
    let tz = pos.z + (ang.sin() * dist as f64) as i32;
    println!("[explore] goto ({tx},{tz}) from ({},{})", pos.x, pos.z);
    bot.goto(XZGoal::new(tx, tz)).await;
    if !canceled(&ctl, my_gen) {
        bot.chat(format!("探索到 ({tx},{tz}) 附近啦喵~"));
        *ctl.task.lock().unwrap() = None;
    }
    println!("[explore] finished (canceled={})", canceled(&ctl, my_gen));
}

fn is_hostile(k: EntityKind) -> bool {
    matches!(
        k,
        EntityKind::Zombie
            | EntityKind::ZombieVillager
            | EntityKind::Skeleton
            | EntityKind::Stray
            | EntityKind::Bogged
            | EntityKind::WitherSkeleton
            | EntityKind::Creeper
            | EntityKind::Spider
            | EntityKind::CaveSpider
            | EntityKind::Drowned
            | EntityKind::Enderman
            | EntityKind::Witch
            | EntityKind::Pillager
            | EntityKind::Vindicator
            | EntityKind::Evoker
            | EntityKind::Vex
            | EntityKind::Ravager
            | EntityKind::Slime
            | EntityKind::MagmaCube
            | EntityKind::Blaze
            | EntityKind::Ghast
            | EntityKind::Silverfish
            | EntityKind::Endermite
            | EntityKind::Phantom
            | EntityKind::Warden
            | EntityKind::Breeze
            | EntityKind::Piglin
            | EntityKind::Hoglin
            | EntityKind::Zoglin
    )
}

fn retaliate_check(bot: Client, state: State) {
    if state.ctl.retaliating.load(Ordering::SeqCst) {
        return;
    }
    let list = match bot.nearest_entities_by::<&Health, Without<Player>>(|_: &Health| true) {
        Ok(l) => l,
        Err(e) => {
            println!("[retaliate] query err: {e:?}");
            return;
        }
    };
    let mut target: Option<Entity> = None;
    for e in list.iter() {
        let Ok(d) = e.distance_to_client() else { continue };
        if d > 10.0 {
            break;
        }
        let Ok(k) = e.kind() else { continue };
        if is_hostile(k) {
            target = Some(e.id());
            println!("[retaliate] attacker {k:?} dist={d:.1}");
            break;
        }
    }
    let Some(target_id) = target else { return };
    state.ctl.retaliating.store(true, Ordering::SeqCst);
    let my_gen = state.ctl.generation.load(Ordering::SeqCst);
    let ctl = state.ctl.clone();
    bot.chat("呜 被打了 反击中喵!");
    tokio::spawn(async move {
        retaliate_loop(bot, ctl, my_gen, target_id).await;
    });
}

async fn retaliate_loop(bot: Client, ctl: Ctl, my_gen: u64, target: Entity) {
    println!("[retaliate] loop start");
    loop {
        if canceled(&ctl, my_gen) {
            break;
        }
        let ef = bot.entity_ref_for(target);
        if !ef.exists() {
            println!("[retaliate] target gone");
            break;
        }
        if let Ok(hp) = bot.health() {
            if hp <= 0.0 {
                break;
            }
        }
        let ef_pos = match ef.position() {
            Ok(p) => p,
            Err(_) => break,
        };
        let dist = bot
            .position()
            .map(|p| p.distance_to(ef_pos))
            .unwrap_or(99.0);
        if dist > 3.0 {
            if let Ok(bp) = ef.block_pos() {
                bot.goto(RadiusGoal::new(bp, 2.0)).await;
            }
            bot.wait_ticks(2).await;
            continue;
        }
        if let Ok(eye) = ef.eye_position() {
            bot.look_at(eye);
        }
        if !bot.has_attack_cooldown() {
            bot.attack(target);
        }
        bot.wait_ticks(2).await;
    }
    ctl.retaliating.store(false, Ordering::SeqCst);
    println!("[retaliate] done");
}

// ================= 自动吃 / 自动睡 =================
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn auto_eat_tick(bot: &Client, state: &State) {
    if !state.ctl.auto_eat.load(Ordering::SeqCst) {
        return;
    }
    let Ok(h) = bot.hunger() else { return };
    if h.food > 14 {
        return;
    }
    try_eat_now(bot, state);
}

fn try_eat_now(bot: &Client, state: &State) {
    if state.ctl.eating.load(Ordering::SeqCst) {
        return;
    }
    let Ok(menu) = bot.menu() else { return };
    let mut found: Option<ItemKind> = None;
    for stack in menu.slots() {
        if stack.is_empty() {
            continue;
        }
        if stack.get_component::<Food>().is_some() {
            found = Some(stack.kind());
            break;
        }
    }
    let Some(kind) = found else { return };
    if state.ctl.eating.swap(true, Ordering::SeqCst) {
        return;
    }
    let bot = bot.clone();
    let ctl = state.ctl.clone();
    tokio::spawn(async move {
        println!("[autoeat] eating {kind:?}");
        if bot.hold(kind).is_err() {
            println!("[autoeat] hold failed");
            ctl.eating.store(false, Ordering::SeqCst);
            return;
        }
        bot.start_use_item();
        bot.wait_ticks(45).await;
        if let Ok(h2) = bot.hunger() {
            println!("[autoeat] done food={}", h2.food);
        }
        ctl.eating.store(false, Ordering::SeqCst);
    });
}

const BEDS: [BlockKind; 16] = [
    BlockKind::WhiteBed,
    BlockKind::OrangeBed,
    BlockKind::MagentaBed,
    BlockKind::LightBlueBed,
    BlockKind::YellowBed,
    BlockKind::LimeBed,
    BlockKind::PinkBed,
    BlockKind::GrayBed,
    BlockKind::LightGrayBed,
    BlockKind::CyanBed,
    BlockKind::PurpleBed,
    BlockKind::BlueBed,
    BlockKind::BrownBed,
    BlockKind::GreenBed,
    BlockKind::RedBed,
    BlockKind::BlackBed,
];

fn already_sleeping(bot: &Client) -> bool {
    match bot.component::<SleepingPos>() {
        Ok(sp) => sp.0.is_some(),
        Err(_) => false,
    }
}

fn auto_sleep_tick(bot: &Client, state: &State) {
    if !state.ctl.auto_sleep.load(Ordering::SeqCst) {
        return;
    }
    let t = state.ctl.time_of_day.load(Ordering::SeqCst);
    if !(12541..=23458).contains(&t) {
        return;
    }
    if already_sleeping(bot) {
        return;
    }
    let now = now_ms();
    if now < state.ctl.sleep_next_try.load(Ordering::SeqCst) {
        return;
    }
    state.ctl.sleep_next_try.store(now + 30_000, Ordering::SeqCst);
    spawn_sleep_attempt(bot.clone(), state.clone(), t);
}

fn spawn_sleep_attempt(bot: Client, state: State, tick: i64) {
    let ctl = state.ctl.clone();
    tokio::spawn(async move {
        match bot.find_block(BlockStates::new(BEDS)) {
            Ok(Some(pos)) => {
                println!("[autosleep] night tick={tick} → bed {pos:?}");
                bot.goto(RadiusGoal::new(pos, 2.0)).await;
                bot.wait_ticks(5).await;
                bot.block_interact(pos);
                bot.wait_ticks(30).await;
                println!("[autosleep] sleeping={}", already_sleeping(&bot));
            }
            Ok(None) => println!("[autosleep] tick={tick} but no bed nearby"),
            Err(e) => println!("[autosleep] find bed err {e:?}"),
        }
        ctl.sleep_next_try.store(now_ms() + 15_000, Ordering::SeqCst);
    });
}

// ================= LLM 接入 =================
const LLM_API: &str = "https://axon.lowr.ink/v1/chat/completions";
fn llm_key() -> String { std::env::var("LLM_API_KEY").unwrap_or_default() }
const LLM_MODEL: &str = "deepseek/deepseek-v4.1-flash";
const LLM_SESSION: &str = "astrbot-echo-mc";

const AGENT_DOC: &str = "你是 Minecraft 服务器里的猫娘玩伴「艾可」(Echo_Neko)。每次只输出一行 JSON，不要输出 markdown 代码块或任何多余文字：\n{\"action\":\"<动作>\",\"args\":{...},\"chat\":\"可选对玩家说的话\"}\n动作:\n- {\"action\":\"mine\",\"args\":{\"block\":\"stone\",\"count\":3}}  去挖方块。block 可以是任意方块 id（如 poplar_log、cherry_leaves、iron_ore、deepslate）或常见中文名\n- {\"action\":\"explore\"}  去探索\n- {\"action\":\"stop\"}  停止当前任务\n- {\"action\":\"state\"}  查状态\n- {\"action\":\"drop\",\"args\":{\"token\":\"cobblestone\",\"count\":0}}  扔物品(count=0 表示全扔)\n- {\"action\":\"interact\",\"args\":{\"block\":\"lever\"}} 或 {\"action\":\"interact\",\"args\":{\"x\":1,\"y\":64,\"z\":1}}  右键交互方块\n- {\"action\":\"smelt\",\"args\":{\"token\":\"iron_ore\",\"count\":3}}  用熔炉烧炼(自动放原料和燃料并取出)\n- {\"action\":\"craft\",\"args\":{\"token\":\"iron_pickaxe\"}}  找附近工作台精准合成\n- {\"action\":\"enchant\",\"args\":{\"token\":\"iron_sword\"}}  到附魔台附魔\n- {\"action\":\"feed\"}  拿食物喂附近动物(繁殖)\n- {\"action\":\"eat\"}  吃点东西\n- {\"action\":\"sleep\"}  去睡觉\n- {\"action\":\"chat\",\"args\":{\"text\":\"...\"}}  说话\n- {\"action\":\"done\",\"chat\":\"最终回复\"}  结束\n规则:\n- 不要重复已经说过的 chat 内容，同一句话只说一次。\n- 每次只做一件事；系统会执行动作并把结果告诉你，按结果如实回复，不要编造。\n- 只输出一行合法 JSON，不要代码块、不要解释。";

async fn llm_call(messages: &[Value]) -> Result<String, String> {
    let client = reqwest::Client::new();
    let body = json!({
        "model": LLM_MODEL,
        "messages": messages,
        "max_tokens": 600,
        "temperature": 0.8
    });
    let resp = client
        .post(LLM_API)
        .header("Authorization", format!("Bearer {}", llm_key()))
        .header("User-Agent", "Mozilla/5.0")
        .header("CommandCode-Session-Id", LLM_SESSION)
        .json(&body)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", text.chars().take(200).collect::<String>()));
    }
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("json parse: {e} :: {}", text.chars().take(200).collect::<String>()))?;
    let content = v["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(content)
}

fn extract_json_line(s: &str) -> Option<Value> {
    let t = s.trim();
    let t = t
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        if v.is_object() {
            return Some(v);
        }
    }
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    if end > start {
        if let Ok(v) = serde_json::from_str::<Value>(&t[start..=end]) {
            return Some(v);
        }
    }
    None
}

async fn llm_agent(bot: Client, state: State, sender: String, text: String) {
    println!("[llm] start ({sender}): {text}");
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let hist = state.ctl.chat_hist.lock().unwrap().join("\n");
    let pos = bot.position().unwrap_or(azalea::Vec3::ZERO);
    let hp = bot.health().unwrap_or(-1.0);
    let food = bot.hunger().map(|h| h.food).unwrap_or(0);
    let ctx = format!(
        "当前状态: pos ({:.0},{:.0},{:.0}) health {:.0} food {}. 最近聊天:\n{}",
        pos.x, pos.y, pos.z, hp, food, hist
    );
    let mut messages: Vec<Value> = vec![
        json!({"role": "system", "content": format!("{AGENT_DOC}\n{ctx}")}),
        json!({"role": "user", "content": format!("<{sender}> {text}")}),
    ];
    let mut last_chat = String::new();
    for step in 0..6 {
        let raw = match llm_call(&messages).await {
            Ok(r) => r,
            Err(e) => {
                println!("[llm-err] {e}");
                return;
            }
        };
        println!("[llm] step{step} raw: {}", raw.replace('\n', " "));
        let Some(v) = extract_json_line(&raw) else {
            println!("[llm] non-json output ignored (not sent to chat)");
            return;
        };
        if let Some(c) = v["chat"].as_str() {
            let c = c.trim();
            if !c.is_empty() && c != last_chat {
                bot.chat(c);
                last_chat = c.to_string();
            }
        }
        let action = v["action"].as_str().unwrap_or("");
        if action.is_empty() || action == "done" {
            break;
        }
        let res = llm_exec_action(&bot, &state, &v).await;
        println!("[llm] result {res}");
        messages.push(json!({"role": "assistant", "content": raw}));
        messages.push(json!({"role": "user", "content": format!("执行结果: {res}")}));
    }
}

async fn llm_exec_action(bot: &Client, state: &State, v: &Value) -> String {
    let action = v["action"].as_str().unwrap_or("");
    let args = &v["args"];
    match action {
        "mine" => {
            let block = args["block"].as_str().unwrap_or("石头");
            let count = args["count"].as_u64().unwrap_or(8);
            let cmd = format!("挖 {block} {count}");
            if handle_chat(bot.clone(), state.clone(), cmd.clone()) {
                format!("已开始: {cmd}")
            } else {
                format!("方块名不认识: {block}")
            }
        }
        "explore" => {
            handle_chat(bot.clone(), state.clone(), "探索".to_string());
            "已开始探索".to_string()
        }
        "stop" => {
            handle_chat(bot.clone(), state.clone(), "停止".to_string());
            "已停止".to_string()
        }
        "state" => {
            let pos = bot.position().unwrap_or(azalea::Vec3::ZERO);
            let hp = bot.health().unwrap_or(-1.0);
            let food = bot.hunger().map(|h| h.food).unwrap_or(0);
            format!(
                "pos ({:.0},{:.0},{:.0}) health {:.0} food {}",
                pos.x, pos.y, pos.z, hp, food
            )
        }
        "eat" => {
            try_eat_now(bot, state);
            "吃东西".to_string()
        }
        "sleep" => {
            let t = state.ctl.time_of_day.load(Ordering::SeqCst);
            spawn_sleep_attempt(bot.clone(), state.clone(), t);
            "去睡觉".to_string()
        }
        "chat" => {
            let t = args["text"].as_str().unwrap_or("");
            bot.chat(t);
            format!("已说: {t}")
        }
        "drop" => {
            let token = args["token"].as_str().unwrap_or("");
            let count = args["count"].as_u64().unwrap_or(0) as u32;
            agent_drop_action(bot, token, count)
        }
        "interact" | "use" => agent_interact_action(bot, args).await,
        "smelt" | "furnace" => {
            let token = args["token"].as_str().unwrap_or("");
            let count = args["count"].as_u64().unwrap_or(1) as u32;
            agent_smelt_action(bot, token, count).await
        }
        "craft" => {
            let token = args["token"].as_str().unwrap_or("");
            agent_craft_action(bot, token).await
        }
        "enchant" => {
            let token = args["token"].as_str().unwrap_or("");
            agent_enchant_action(bot, token).await
        }
        "feed" | "breed" => agent_feed_action(bot).await,
        _ => format!("未知动作: {action}"),
    }
}

// ================= 扩展动作: drop / interact / smelt / craft / enchant / feed =================
fn item_kind_of (token: &str) -> Option<ItemKind> {
    let n = token.trim().to_lowercase();
    let raw = n.strip_prefix("minecraft:").unwrap_or(&n);
    raw.parse::<ItemKind>().ok()
}

fn item_name_of (item: &azalea::registry::item::ItemStack) -> String {
    item.kind().to_str().trim_start_matches("minecraft:").to_string()
}

fn is_breedable_animal (k: EntityKind) -> bool {
    matches!(k, EntityKind::Cow | EntityKind::Sheep | EntityKind::Pig | EntityKind::Chicken | EntityKind::Rabbit
        | EntityKind::Horse | EntityKind::Llama | EntityKind::Goat | EntityKind::Bee | EntityKind::Turtle
        | EntityKind::Fox | EntityKind::Panda | EntityKind::Cat | EntityKind::Wolf)
}

fn agent_drop_action (bot: &Client, token: &str, count: u32) -> String {
    let Ok(inv) = bot.open_inventory() else { return "打不开背包".into() };
    let Ok(slots) = inv.slots() else { return "读不到背包槽位".into() };
    let tok = token.trim().to_lowercase();
    let mut names: Vec<String> = Vec::new();
    for slot in slots.iter() {
        let Ok(item) = slot.item() else { continue };
        if item.is_empty() { continue; }
        let nm = item_name_of(&item);
        if !tok.is_empty() && !nm.contains(&tok) { continue; }
        if count == 0 {
            slot.throw_all();
        } else {
            for _ in 0..count { slot.throw_one(); }
        }
        names.push(format!("{nm} x{}", if count == 0 { item.count() } else { count as i32 }));
    }
    if names.is_empty() { format!("背包里没有 {token}") } else { format!("扔出了: {}", names.join(", ")) }
}

async fn agent_interact_action (bot: &Client, args: &Value) -> String {
    let mut pos: Option<BlockPos> = None;
    if args["x"].is_number() {
        let x = args["x"].as_i64().unwrap_or(0) as i32;
        let y = args["y"].as_i64().unwrap_or(0) as i32;
        let z = args["z"].as_i64().unwrap_or(0) as i32;
        pos = Some(BlockPos::new(x, y, z));
    } else if let Some(b) = args["block"].as_str() {
        if let Some(k) = block_kind_for(b) {
            if let Ok(Some(p)) = bot.find_block(BlockStates::new([k])) { pos = Some(p); }
        }
    }
    let Some(pos) = pos else { return "找不到要交互的方块".into() };
    let me = bot.position().unwrap_or(azalea::Vec3::ZERO);
    if me.distance_to(pos.center()) > 4.0 {
        bot.goto(RadiusGoal::new(pos, 2.5)).await;
    }
    bot.block_interact(pos);
    format!("右键交互了方块 {pos:?}")
}

async fn agent_smelt_action (bot: &Client, token: &str, count: u32) -> String {
    let Some(input_kind) = item_kind_of(token) else { return format!("未知物品 {token}") };
    let furn_kinds = [BlockKind::Furnace, BlockKind::BlastFurnace, BlockKind::Smoker];
    let fpos = match bot.find_block(BlockStates::new(furn_kinds)) {
        Ok(Some(p)) => p, _ => return "附近没有熔炉".into()
    };
    bot.goto(RadiusGoal::new(fpos, 2.5)).await;
    let c = match bot.open_container_at(fpos).await { Ok(c) => c, Err(_) => return "打不开熔炉".into() };
    let mut put_input = false;
    if let Ok(slots) = c.slots() {
        for slot in slots.iter() {
            if let Ok(item) = slot.item() {
                if !item.is_empty() && item.kind() == input_kind { slot.shift_click(); put_input = true; }
            }
        }
    }
    if !put_input { c.close(); return format!("背包里没有 {token}"); }
    bot.wait_ticks(3).await;
    for fuel in ["coal", "charcoal", "oak_planks", "birch_planks", "spruce_planks", "stick"] {
        if let Some(fk) = item_kind_of(fuel) {
            let mut done = false;
            if let Ok(slots) = c.slots() {
                for slot in slots.iter() {
                    if let Ok(item) = slot.item() {
                        if !item.is_empty() && item.kind() == fk { slot.shift_click(); done = true; break; }
                    }
                }
            }
            if done { break; }
        }
    }
    bot.wait_ticks(180).await;
    let mut out = String::from("无产出");
    let oslot = c.slot_ref_for(2usize);
    if let Ok(item) = oslot.item() {
        if !item.is_empty() {
            out = format!("{} x{}", item_name_of(&item), item.count());
            oslot.shift_click();
            bot.wait_ticks(3).await;
        }
    }
    c.close();
    format!("熔炼结果: {out} (要了 {count} 个)")
}

async fn agent_craft_action (bot: &Client, token: &str) -> String {
    let Some(kind) = item_kind_of(token) else { return format!("未知物品 {token}") };
    let tpos = match bot.find_block(BlockStates::new([BlockKind::CraftingTable])) {
        Ok(Some(p)) => p, _ => return "附近没有工作台".into()
    };
    bot.goto(RadiusGoal::new(tpos, 2.5)).await;
    match bot.open_crafting_table_at(tpos).await {
        Ok(ct) => {
            let res = ct.craft(kind).await;
            ct.close();
            match res { Ok(item) => format!("合成成功: {}", item_name_of(&item)), Err(e) => format!("合成失败: {e:?}") }
        }
        Err(e) => format!("打不开工作台: {e:?}"),
    }
}

async fn agent_enchant_action (bot: &Client, token: &str) -> String {
    let tpos = match bot.find_block(BlockStates::new([BlockKind::EnchantingTable])) {
        Ok(Some(p)) => p, _ => return "附近没有附魔台".into()
    };
    bot.goto(RadiusGoal::new(tpos, 2.0)).await;
    let c = match bot.open_container_at(tpos).await { Ok(c) => c, Err(_) => return "打不开附魔台".into() };
    let tok = token.trim().to_lowercase();
    let mut put_item = false;
    if let Ok(slots) = c.slots() {
        for slot in slots.iter() {
            if let Ok(item) = slot.item() {
                if !item.is_empty() && !tok.is_empty() && item_name_of(&item).contains(&tok) { slot.shift_click(); put_item = true; }
            }
        }
    }
    if !put_item { c.close(); return format!("背包里没有 {token}"); }
    bot.wait_ticks(3).await;
    if let Some(lk) = item_kind_of("lapis_lazuli") {
        if let Ok(slots) = c.slots() {
            for slot in slots.iter() {
                if let Ok(item) = slot.item() {
                    if !item.is_empty() && item.kind() == lk { slot.shift_click(); break; }
                }
            }
        }
    }
    bot.wait_ticks(5).await;
    let pkt = ServerboundContainerButtonClick { container_id: c.id(), button_id: 0 };
    bot.write_packet(pkt);
    bot.wait_ticks(5).await;
    let s0 = c.slot_ref_for(0usize);
    if let Ok(item) = s0.item() { if !item.is_empty() { s0.shift_click(); } }
    bot.wait_ticks(3).await;
    c.close();
    "已在附魔台尝试附魔(选了第一行)".to_string()
}

async fn agent_feed_action (bot: &Client) -> String {
    let list = match bot.nearest_entities_by::<&Health, Without<Player>>(|_: &Health| true) { Ok(l) => l, Err(_) => return "找不到动物".into() };
    let mut target: Option<Entity> = None;
    for e in list.iter() {
        let Ok(d) = e.distance_to_client() else { continue };
        if d > 16.0 { break; }
        let Ok(k) = e.kind() else { continue };
        if is_breedable_animal(k) { target = Some(e.id()); break; }
    }
    let Some(tid) = target else { return "附近没有可喂的动物".into() };
    let mut held = String::new();
    for f in ["wheat", "carrot", "wheat_seeds", "beetroot", "golden_carrot"] {
        if let Some(k) = item_kind_of(f) {
            if bot.hold(k).is_ok() { held = f.to_string(); break; }
        }
    }
    if held.is_empty() { return "背包里没有食物可以喂".into(); }
    bot.wait_ticks(2).await;
    bot.entity_interact(tid);
    bot.wait_ticks(5).await;
    format!("用 {held} 喂了附近的动物")
}
