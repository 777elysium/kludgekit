# KludgeKit

A Linux app for **Royal Kludge (RK) keyboards**: lighting effects, per-key colours with presets
and exact hex/JSON colour maps, key remapping, software macros, per-game profiles with automatic
switching, idle dimming, a top-row (1–0 / F1–F12) indicator, a tray icon and a command line.
It starts with your session and applies your profile at login and whenever the keyboard is
plugged in.

> **Independent project.** Not made by, affiliated with or endorsed by Royal Kludge. It contains no
> proprietary binaries, firmware or code from Royal Kludge. The keyboard protocol was worked out by
> observing how the official software talks to the keyboard, and is documented in
> [docs/PROTOCOL.md](docs/PROTOCOL.md).

## Supported keyboards

| Keyboard | USB ID | Chip | Status |
|---|---|---|---|
| RK61 hot-swap RGB | `0c45:8016` | Sonix | **Supported**: everything above |
| Most other RK models (RK61 older version, RK68, RK84, RK100, …) | `258a:xxxx` | Sinowealth | **Detected**, can't change settings yet |

Check yours: plug the keyboard in by cable and run `lsusb`. If it's an RK keyboard KludgeKit
doesn't support yet, run `kludgekit report` and attach the output to an issue. It reads device
listings only and sends nothing to the keyboard. Support is added model by model: a layout file
(see below) plus a test by someone who owns the keyboard.

## Quick start (prebuilt)

Download from the [Releases page](../../releases/latest), then either:

- **AppImage:** `chmod +x KludgeKit-x86_64.AppImage` and double-click it, or
- **Binary:** extract `kludgekit-<version>-linux-x86_64.tar.gz` and run `sh install.sh`
  (adds KludgeKit to your app menu), or just `./kludgekit`.

The first time, click **Allow access** in the app, or install the udev rule yourself (below).

Coming from **RK61 Keyboard** (the old name)? Your settings and profiles are copied from
`~/.config/rk61-rgb/` the first time KludgeKit starts, and the old menu entry and autostart entry
are replaced.

## udev rule

KludgeKit needs permission to talk to the keyboard (and to type macros) without root. The rule is
[`packaging/60-kludgekit.rules`](packaging/60-kludgekit.rules). It covers the RK61 (`0c45:8016`),
each product ID RK's own software lists for its `258a` keyboards (one by one, so other brands'
devices using the same chip maker are left alone), and `/dev/uinput` for macros. It uses
`TAG+="uaccess"`, which grants access to whoever is logged in at the computer, with no group
membership and no world-writable `MODE`.

```sh
sudo cp packaging/60-kludgekit.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Unplug and replug the keyboard afterwards. The file must keep a number below 73: `uaccess` is
applied by systemd's `73-seat-late.rules`, so a `99-` rule would be ignored. Distribution packages
should install it to `/usr/lib/udev/rules.d/`.

## Macros

Macros type text and key combinations: `text gg wp`, `keys ctrl+shift+t`, `wait 200`, one step
per line. Write or record them on the **Macros** tab (7 per profile), then give a key
"Macro 1"–"Macro 7" on the **Keys** tab and press **Apply keys**.

How it works: the macro key is remapped in the keyboard to a spare function key (F14–F19 or F24),
and the KludgeKit helper types the macro through a virtual keyboard. So macros work while the
helper runs on this computer (it starts at login), not on another computer or before you log in.
F13 and F20–F23 are never used, because the standard Linux keymap uses them for opening Settings,
muting the microphone and the touchpad. Text is typed as on a US keyboard layout.

Each macro runs **once** per press, **repeats while held**, or **toggles a loop** on and off,
with a pause between rounds you choose (150 ms by default). Pressing a macro key while a macro is
playing stops it, and every key the macro was holding is released, even if the keyboard is
unplugged halfway.

From the command line or a desktop shortcut: `kludgekit macro play 1`.

## Reactive keys

On the **Lighting** tab, turn on **Flash keys when I press them**: a pressed key jumps to the
flash colour (white by default), stays lit while held, and fades back to its own colour (250 ms by
default, 50–3000 ms). **Ripple** also sends a ring of light out to the neighbouring keys. It works
with Static, Per-key colours, Off (keys light up out of darkness) and the software effects (Fire,
Audio meter, Network); the keyboard's built-in effects are animated inside it and frames would
hide them.

**Style** sets what a press does:

| Style | What you see |
| --- | --- |
| Flash | the key lights up and fades back |
| Ripple | a ring of light spreads to the neighbouring keys |
| Crosshair beam | a fading cross along the key's row and column |
| Heatmap / combo | each press heats the key up (brighter, then towards red); it cools down over **Heat decay** |
| Neighbour sparkle | the key and 1–2 random neighbours (within 1.2 keys) light up with a short trail |
| Latch toggle | each press turns a lasting highlight on or off (Caps Lock, crouch, aim) |
| Cooldown timer | a press starts a countdown: dim red pulse, then it blinks bright when ready (presses while it counts are ignored) |
| Flask / duration timer | a press lights the key in its colour, draining to dim over the effect's duration (4 s unless the key sets its own); with a recharge time it then counts down like a cooldown |
| Hold spotlight | while the key is held it glows and the rest of the keyboard dims (modifiers: Shift, Ctrl, Alt) |

Keys can differ: on **Per-key colours**, switch the **Editing layer** to **Reactive colour** and
click keys to give them their own colour or their own style (a latch on Caps Lock, an 8-second
cooldown on Q), put them back to the profile default, or set them to **disabled / no trigger** so
they never trigger any style (Shift, Tab, a held movement key). A key's own colour replaces the
style's colour, ripples and beams included. Latches, cooldowns and heat end when the profile
changes or KludgeKit stops, so the keyboard is left on its plain colours.

In a profile file (see Importing a profile):

```json
"reactive": {"effect": "crosshair", "color": "#FFFFFF", "fade_ms": 350, "decay_ms": 2000, "cooldown_s": 5},
"keys": {
  "Q": {"base": "#3050FF", "reactive": {"style": "cooldown", "cooldown_s": 8}},
  "CapsLock": {"reactive": {"style": "latch", "color": "#FFB000"}},
  "W": {"reactive": {"style": "heatmap", "color": "#00E5FF"}},
  "1": {"reactive": {"style": "flask", "duration_s": 4, "cooldown_s": 6, "color": "#E6001E"}},
  "LAlt": {"reactive": {"style": "spotlight"}},
  "LeftShift": {"reactive": null}
}
```

The helper reads key presses from the keyboard's own reports (so only this keyboard counts, and no
extra permission is needed) and streams per-key frames at up to ~30 a second, only while something
is lit or fading: nothing is sent while you're not typing. Frames aren't stored in the keyboard's
memory. If keys flicker or show wrong colours, slow the frames down with
`pkill -f "kludgekit[ ]service"; KLUDGEKIT_FRAME_PAGE_MS=4 kludgekit service`. Command line:
`kludgekit reactive on --color ffffff --fade 250 --style ripple` (also `--decay MS` and
`--cooldown SECONDS`).

## Game profiles

Bind a profile to a game on the **Game** tab (program names like `PathOfExile.exe`, `soh.exe` or
`openmw`, or Steam AppIDs). Then choose when it applies:

- **while the game is running**, or
- **while its window has focus (KDE Plasma)**: alt-tab out and your ★ active profile comes back.
  KludgeKit loads a small KWin script that tells it which window has focus (KWin scripting over
  D-Bus); it only accepts those reports from KWin itself. Macros switch instantly. Lighting and
  keys follow too, but at most once every few seconds, because every switch is written to the
  keyboard's memory.

To see which profile each window gets, stop the background helper and run it in a terminal:
`pkill -f "kludgekit[ ]service"; kludgekit service`. (The `[ ]` stops `pkill` from matching its
own shell.) It logs focus changes, macro plays and reactive keys turning on or off.

## Software effects

Besides the keyboard's built-in effects, the **Effect** list has three that KludgeKit's helper
draws about 30 times a second over your per-key colours (which also stay on the keyboard as its
resting colours):

- **Fire**: flames in deep red, orange and gold rise from the bottom row; Speed sets how fast.
- **Audio meter**: a spectrum of whatever is playing (any output: onboard, USB, Bluetooth,
  virtual), bass on the left, filling from the bottom row. It records the default output's monitor
  with `parec` (or `pw-record`), follows you when you switch outputs, and shows just your colours
  when it's silent or can't record.
- **Network (DDP / E1.31)**: KludgeKit listens for DDP on `127.0.0.1:4048` and E1.31 (sACN) on
  `127.0.0.1:5568`, universe 1 (all changeable; "Local network too" listens on every address).
  Any LED tool that sends to a network device (DDP or E1.31) can paint the keys. LED *n* is the *n*th key in physical order, rows
  top to bottom and left to right (`Esc 1 … Backspace`, `Tab … \`, `Caps … Enter`,
  `LShift … RShift`, `LCtrl Win LAlt Space RAlt Menu RCtrl Fn`); for E1.31, channels from 1 are
  R, G, B per LED. Without a sender, your colours show. Try it with `kludgekit net-test`
  (DDP) or `kludgekit net-test --e131`.

Stopping KludgeKit (Quit, logging out, `kill`, Ctrl+C) finishes the frame being sent and puts the
resting colours back, so keys never stay stuck mid-flash or mid-flame.

## Slay the Spire

KludgeKit can show your Slay the Spire run on the keys, through the CommunicationMod mod (the
game itself runs natively on Linux):

1. Subscribe to **ModTheSpire**, **BaseMod** and **CommunicationMod** on the Steam Workshop.
2. Press **Settings → Game data → Set up Slay the Spire** (or run `kludgekit spire setup`). This
   tells CommunicationMod to start KludgeKit with the game (through a small launcher in
   `~/.local/share/kludgekit/`, so folder names with spaces are fine). Do it again if you move
   the KludgeKit program.
3. Start Slay the Spire with mods (ModTheSpire), tick BaseMod and CommunicationMod, and play.
   The helper has to be running.

The whole board shows the run in three layers:

1. **Character, stance and room:** in a fight, your character's colour at about a quarter
   (Ironclad crimson, Silent emerald, Defect sapphire, Watcher violet); outside fights a warm
   campfire gold. The Watcher's
   stances have their own effects: **Calm** a slow tide of blues rolling across the board,
   **Wrath** flickering fire, hottest along the bottom rows, **Divinity** golden rays turning
   around the middle, each starting with a ring of its colour bursting out from the centre.
2. **Keys:** your hand on 1–0 (the game's card hotkeys) by card type: attacks red, skills cyan,
   powers gold, status and curses purple, dim when you can't play them. **E** pulses white-gold
   when you're out of moves (no energy or nothing playable). **Q, W, R** are your potion slots,
   lit while they hold a potion you can use.
3. **Events:** a metallic shield wave rises when you gain block, with a faint shield border while
   you have block; the edges bleed red when you're hit and pulse slowly under a quarter HP; an
   emerald wash rises when you heal and a golden fanfare when you win a fight; the board fades
   to a slow crimson pulse when you die.

CommunicationMod reports the game only when it's waiting for you, so damage taken during the
enemies' turn shows when your next turn starts. It doesn't send the Watcher's stance, so
KludgeKit follows it from the cards you play: Eruption, Tantrum, Crescendo and Indignation into
Wrath; Vigilance, Tranquility, Meditate and Inner Peace into Calm; Empty Body, Empty Fist and
Empty Mind out of a stance; Blasphemy or reaching ten Mantra into Divinity until your next turn;
every fight starts with no stance. A `stance` field on the player is used instead when something
sends one. When the game closes, the board goes back to your profile.

**Settings → Game data → Slay the Spire** shows the run as it's read (character, HP, block,
energy, stance), has test buttons (Switch character, Watcher stances, Gain block, Take damage,
No moves left, Victory) that play each look for a few seconds, and lists the setup steps and an
example of the state KludgeKit reads. `kludgekit spire preview SCENE` prints a frame
(`ironclad`, `silent`, `defect`, `watcher`, `calm`, `wrath`, `divinity`, `campfire`, `block`,
`damage`, `no-moves`, `low-hp`, `heal`, `victory`, `death`); `~/.config/kludgekit/spire.log` says
what the connector is doing.

### Slay the Spire 2

Slay the Spire 2 has its own provider (`src/gsi/sts2.rs`) and profile (`src/profiles/sts2.rs`),
sharing the first game's hand, potion and event shaders. The helper looks for the game every few
seconds and follows the first source that answers, ten times a second:

1. **A companion mod** writing `/dev/shm/sts2_gsi.json` (used while the file keeps changing):

   ```json
   {"character": "THE_REGENT", "room_type": "Combat", "in_combat": true,
    "current_hp": 61, "max_hp": 75, "block": 5, "energy": 2, "max_energy": 3,
    "stars": 3, "sovereign_blade": 18,
    "osty_hp": 12, "osty_max_hp": 15, "osty_alive": true,
    "orbs": ["Lightning", "Frost"], "orb_slots": 3,
    "hand": [{"type": "Attack", "can_play": true}],
    "potions": [true, null, false], "game_over": null}
   ```

   `character` is `IRONCLAD`, `THE_SILENT`, `DEFECT`, `THE_REGENT` or `THE_NECROBINDER`;
   `room_type` is `Combat`, `Elite`, `Boss`, `Campfire`/`Rest`, `Shop`, `Event` or `Treasure`.
2. **[STS2MCP](https://github.com/Gennadiyev/STS2MCP)** on 127.0.0.1:15526. Install it and
   enable it in the game's mod settings. KludgeKit only reads it (`GET /api/v1/singleplayer`)
   and never sends an action; single-player runs only.
3. **The run save** (`current_run.save`), only while the game runs and nothing else answers:
   character and HP between rooms. This one is a best guess at the save's layout and untested.

The board, in three layers:

1. **Character and room**, about a quarter bright and slowly moving: Ironclad forged
   crimson-charcoal, Silent deep forest emerald, Defect electric sapphire-cyan, Regent royal
   blue with twinkling gold stars, Necrobinder bone-violet drifting into teal; warm amber-gold
   at a campfire or in a shop.
2. **Keys:** the hand on 1–0, E when you're out of moves and potions on Q W R, as in the first
   game. The Regent's Stars light **Y U I O** gold (all four twinkle past four), the Defect's
   orbs light **Y U I O P** in their colours (Lightning yellow, Frost ice blue, Dark violet,
   Glass white, Plasma pink; empty slots faint), and **Tab** breathes teal while the
   Necrobinder's Osty is alive.
3. **Events:** shield wave and border, hit bleed and low-HP pulse, heal wash; a golden fanfare
   sweeping out along the home row when you win a fight; gold sparks from the space bar when the
   Regent forges (the Sovereign Blade's damage goes up); a teal ring from Tab when Osty is
   summoned or grows; the crimson fade when you die.

**Settings → Game data → Slay the Spire 2** shows the run as it's read (character, HP, block,
energy, Stars, Osty, orbs and the source) and has a test button for each of the 15 preview
scenes. `kludgekit sts2 preview SCENE [SECONDS]` prints a frame (`ironclad`, `silent`, `defect`,
`regent`, `necrobinder`, `campfire`, `block`, `damage`, `no-moves`, `low-hp`, `heal`, `victory`,
`death`, `forge`, `summon`). The board goes back to your profile five seconds after the game stops
answering.

## Ship of Harkinian

KludgeKit lights the whole board from Ship of Harkinian (the native Linux port of Ocarina of
Time), however you start the game, in three layers:

1. **Tunic and surroundings:** your tunic's colour (Kokiri green, Goron red, Zora blue) at about
   a quarter. On the overworld it's warmer and brighter by day and a deep twilight blue at night;
   in dungeons it takes a violet undertone, in boss rooms darker still with a slow throb.
2. **Keys:** WASD white. J, K and L are your C-left, C-down and C-right items in their icon
   colours (cyan ocarina and Hookshot/Longshot, orange bombs, red Din's Fire, green Farore's Wind,
   blue Nayru's Love, purple Lens of Truth…), dim when out of ammo or magic. At two hearts or less
   the outer keys (Tab, Caps, the Shifts, Left Ctrl, Backslash, Enter) beat crimson twice, like the
   low-health beep.
3. **Events:** a golden fanfare with sparkles rises from Space to the number row when you get
   something new (an item, a song or medallion, an upgrade, a heart container); the edges bleed
   red when you're hit; an emerald-to-pink fairy wash rises when you heal; the board fades to a
   slow crimson pulse when Link falls, until he's back.

Settings → Game data → Ship of Harkinian shows what's being read (hearts, tunic, overworld,
dungeon or boss room) and has test buttons (Toggle tunic, Low hearts, Item get, Damage, Heal,
Death) that play each look on the keyboard for a few seconds. `kludgekit soh preview SCENE`
prints a frame (`kokiri-day`, `goron-night`, `zora-dungeon`, `boss`, `low-hearts`, `item-get`,
`damage`, `heal`, `death`).

Everything comes from the save data, which stays put between SoH versions: hearts, magic,
rupees, tunic, C-buttons and ammo, the time of day, and where you are (the save data's current
entrance, looked up in a table from SoH's own source). Events are found by comparing one read
with the next. When the game closes the board goes back to your profile.

The game doesn't share this data, so KludgeKit reads it from the game's memory (read-only; it
recognises the save data by its shape, so game updates don't need new addresses). On Bazzite and
most distributions (`kernel.yama.ptrace_scope = 1`) a program may only read programs it started,
so other apps can't read, say, your browser's memory. Two ways to work with that:

- **Once:** **Settings → Game data → Allow KludgeKit to read games** (asks for your password;
  `setcap cap_sys_ptrace=ep` on the KludgeKit program, needed again after replacing it with a new
  build). Then the helper finds the running game by itself every 2 seconds, whether you start it
  from Steam, a shortcut or a terminal. **Allow for all programs** turns the restriction off for
  every program instead (survives updates, less safe).
- **Without that:** start the game from KludgeKit (**Launch Ship of Harkinian**, the **Add to app
  menu** entry, or `kludgekit soh launch /path/to/soh.appimage`), so it's KludgeKit's own child.

`kludgekit soh doctor` checks every step (permission, process, save data, helper) while the game
runs; `~/.config/kludgekit/soh.log` says what it's doing.

## NVForever (Fallout: New Vegas)

[NVForever](https://github.com/LootJunkieAzza/NVForever), the open-source New Vegas engine, has
a provider (`src/gsi/nvforever.rs`) and a three-layer Mojave profile
(`src/profiles/nvforever.rs`). Nothing is read from the game's memory.

**Sources.** With nothing to set up, while the engine (`nvforever`) runs the helper follows the
game's own log (`~/.local/share/nvforever/logs`, or your NVForever home's): HP, AP, rads,
V.A.T.S., the Pip-Boy and the HUD colour. NVForever or a code mod can send fuller state packets,
which win over the log while they come (two seconds of quiet and the board goes back to the log
or your profile), as JSON to any of:

- UDP datagrams to `127.0.0.1:41975`
- Unix datagrams to `$XDG_RUNTIME_DIR/nvf_gsi.sock`
- the file `/dev/shm/nvf_gsi.json`, rewritten as it changes

```json
{"hud_color": "Amber", "current_hp": 152, "max_hp": 190, "ap": 61, "max_ap": 85, "rads": 213,
 "hostiles": 2, "enemy_in_sight": false,
 "in_vats": false, "pipboy_open": false, "sneaking": true, "hidden_status": "Caution",
 "weapon_clip": 3, "weapon_max_clip": 13, "is_reloading": false, "is_melee_or_unarmed": false,
 "hotkeys": [true, true, false, true, false, false, false, true],
 "level": 7, "kills": 41, "crits": 9, "dead": false}
```

Every field is optional except `current_hp`. `hud_color` is `Amber`, `Green`, `Blue`, `White`,
`"#rrggbb"` or `[r, g, b]`; `hidden_status` is `Hidden`, `Caution` or `Danger`; rads run
0–1000. A rise in `level`, `kills` or `crits` (or `"crit": true` / `"kill": true` in one
packet) plays its effect. `hostiles` (on the compass) and `enemy_in_sight` decide whether V
pulses; without them it goes by AP alone. NVForever's earlier `"game": "nvforever"` messages still work.

**The board**, in three layers:

1. **Pip-Boy and stealth:** everything in your HUD colour (Pip-Boy amber `#ffb000`, phosphor
   green `#1aff80`, blue, white or your own) at about a quarter. Sneaking shifts it: dim
   stealthy olive-amber when [HIDDEN], pulsing yellow on [CAUTION], a sharp crimson tint on
   [DANGER]. With the Pip-Boy open it brightens, with a CRT scanline rolling down.
2. **Keys:** WASD crisp white over the HUD colour, Tab glowing Pip-Boy, your assigned hotkeys
   on 1–8. V pulses when you have half your AP or more; in V.A.T.S. it and the targeting
   cluster in the middle flood phosphor green. R strobes amber-red when your gun is empty or
   reloading.
3. **Events:** crimson edges when you're hit and a heartbeat on them under a quarter HP; toxic
   lime speckles drifting over the upper-right keys above 400 rads; an emerald-amber wash
   rising from the space bar when you heal; a Vault-Tec gold-and-blue sweep when you level up;
   a white-gold flash from the middle on a critical or a kill; a slow crimson fade when you die.

The log also gives the magazine (R strobes when it's empty or a shotgun is loading round by
round, and pulses amber with a quarter of the magazine or less left; the magazine's size is
learnt from the most rounds seen in each weapon, or a reload), sneaking and how hidden you are, and whether there's anything to target: V only pulses
with half your AP or more **and** a hostile on the compass or an enemy under the crosshair. The
board lights as soon as a save is loaded or a new game starts. The level-up sweep plays when the
game earns you a level (with its level-up sound), and the white flash on each of your kills and
on criticals that carry an effect (the log doesn't note plain criticals). From the log alone the
hotkeys stay off, and the bars move in the game's own steps (37 pips, about 3%); they show full
until the first change is logged.

**Settings → Game data → NVForever** shows what's being read (HP, AP, rads, V.A.T.S., stealth,
magazine, level, and the source), has a test button for each look, and shows the packet
format. `kludgekit nvforever preview SCENE [SECONDS]` prints a frame (`amber`, `green`,
`pipboy`, `vats`, `danger-stealth`, `low-ammo`, `rads`, `damage`, `low-hp`, `heal`,
`level-up`, `crit`, `death`).

## Resident Evil 4 (2005)

The Steam release (`bio4.exe`, running under Proton) shows on the keyboard while you play, however
you start it, with the same three-layer board as the remake (below):

1. **Area mood** at about a quarter: village slate-blue, castle crimson-amber, island steel (from
   the room's stage); merchant violet with a flame flicker at the merchant or the typewriter.
   Cutscenes, in-game events and menus that stop the game dim the board and hide the keys.
2. **Keys:** WASD white; **Space** Ashley's health in the game's colours (green, amber, red
   pulsing) while she's with you; **R** blinks crimson on an empty magazine, pulses amber when a
   quarter or less is left, and blinks green after a reload.
3. **Events:** a health border round the unlit keys (faint green when Fine, amber on Caution, a
   slow pulsing crimson bleed in Danger); a crimson edge flash when hit; a herb-green wash when you
   heal; a slow crimson fade when Leon dies.

On the title screen and in the main menus the keyboard shows your profile as usual. KludgeKit
learns each weapon's full magazine from what it holds (full when you first draw it and after
each reload). The 2005 game has no quick-select and its knife never breaks, so 1–8 stay off and
Space shows Ashley instead. **Settings → Game data → Resident Evil 4 (2005)** has a test button
for each look; `kludgekit re4 preview SCENE [SECONDS]` prints a frame (`village`, `castle`,
`island`, `merchant`, `ada`, `caution`, `danger`, `low-ammo`, `empty-mag`, `reload`, `ashley`,
`damage`, `heal`, `death`).

The game data is read from the game's memory, like Ship of Harkinian above, so it needs
**Settings → Game data → Allow KludgeKit to read games** once (Steam starts the game, not KludgeKit).
KludgeKit finds the game's data through its code (the patterns re4_tweaks uses), not fixed
addresses; the area, merchant, typewriter and cutscene states come from the game's own STATUS
flags and room number (as re4_tweaks names them). `kludgekit re4 doctor` checks each step while the game runs;
`~/.config/kludgekit/re4.log` says what the helper is doing.

Other connectors can use the same layer: send per-key colours to UDP `127.0.0.1:47663` (format
in `src/overlay.rs`).

## Resident Evil 4 (2023 remake)

The remake lights the keyboard through a small REFramework script that KludgeKit ships
(`extras/reframework/autorun/kludgekit_re4r.lua`): plain Lua on REFramework's own API, no
extra DLLs. It writes Leon's state to `reframework/data/kludgekit_re4r.json` whenever something
changes (up to 25 times a second, and once a second anyway), and the helper reads that file.
KludgeKit itself reads nothing from the game.

1. Put REFramework's `dinput8.dll` in the game folder (`…/steamapps/common/RESIDENT EVIL 4
   BIOHAZARD RE4`, two spaces after the 4), and on Proton add the Steam launch option
   `WINEDLLOVERRIDES="dinput8.dll=n,b" %command%`.
2. **Settings → Game data → Resident Evil 4 (2023 remake) → Install Lua script** (or
   `kludgekit re4r install [FOLDER]`). The game folder is found in your Steam libraries, or
   chosen there.
3. Play. The board goes back to your profile three seconds after the file stops changing.

The script reads health, the weapon and its loaded rounds, the knife's durability (from the
knife the game last wore down), the chapter (village 1–6, castle 7–11, island 12–16),
cutscenes, the pause menu and the merchant, using type and method names that other REFramework
mods rely on. The magazine size (otherwise the most rounds seen in that weapon), reloading, the
quick-select slots and the typewriter are best guesses: REFramework's menu (Insert → Script
Generated UI → KludgeKit) and `reframework/data/kludgekit_re4r_status.txt` say which of them it
found, and anything it can't read is left out (those keys stay off).

The board, in three layers:

1. **Zone mood** at about a quarter: village slate-blue, castle crimson-amber, island steel;
   merchant violet with a flame flicker at the merchant or typewriter. Cutscenes and the pause
   menu dim the board and hide the combat keys.
2. **Keys:** WASD white; the assigned quick-select slots on 1–8 (amber 1–4, cyan 5–8); Space the
   knife, emerald-cyan as bright as it is sharp and a dim red pulse once it breaks; R strobing
   crimson on an empty magazine or while reloading.
3. **Events:** a health border round the unlit keys (faint green when Fine, amber on Caution, a
   slow pulsing crimson bleed in Danger); a sharp crimson edge flash when hit; a herb-green wash
   rising when you heal; a quick steel slash cutting across the board when the knife takes wear (a
   parry, a slash that lands or a stealth kill; the game doesn't say which); a slow
   crimson fade when Leon dies.

Playing as **Ada** (Separate Ways, and in the 2005 game Separate Ways and Assignment Ada), the
area's colours take a crimson tint and Esc and Backspace show her red. The remake's script tells
who's playing from whose key-item inventory is live (as the RE4R Archipelago client does); the
2005 game says it itself.

**The Mercenaries:** the script finds the mode's controller and reads the stage (village,
castle, island, docks) and who you're playing (as the RE4R Archipelago client does). The docks
are sea-teal, and Esc and Backspace show your character (Leon blue, Luis brown, Krauser olive,
HUNK grey, Ada red, Wesker gold). The clock drains along the bottom row (green, amber below
half, red pulsing below a fifth and in the last 30 seconds), Caps glows gold with the combo, a
gold ring spreads at every tenth of a combo, and a green wash rises on a time bonus. **Mayhem
Mode:** its gauge fills the number row in your character's colour (pulsing gold once full),
stocked gauges light - and =; switched on, the board burns in your colour round a white-hot
gauge draining away, starting with a burst from the middle. The clock, combo, kills and Mayhem
reads are best guesses at the game's names: the first time the mode runs, the script writes the
controller's real field and method names (with their numbers) to
`reframework/data/kludgekit_re4r_mercenaries.txt`; send that file and the guesses can be put
right.

Settings shows the live readout (who, HP, ammo, knife, zone, chapter, and in the Mercenaries the
clock, combo, kills and Mayhem) and a test button for each of the 19 looks;
`kludgekit re4r preview SCENE [SECONDS]` prints a frame (`village`, `castle`, `island`,
`merchant`, `ada`, `caution`, `danger`, `empty-mag`, `knife-broken`, `damage`, `heal`, `parry`,
`death`, `mercs-docks`, `mercs-last-seconds`, `mercs-time-bonus`, `mercs-combo`,
`mercs-mayhem-ready`, `mercs-mayhem`). The 2005 game (above) uses the same board.

## Resident Evil Requiem

Requiem works the same way as the RE4 remake: a REFramework script KludgeKit ships
(`extras/reframework/autorun/kludgekit_re9.lua`) writes the player's state to
`reframework/data/kludgekit_re9.json`, and the helper reads it. The game has no anti-cheat.

1. Put REFramework's `dinput8.dll` in the game folder (`re9.exe`'s), and on Proton add the Steam
   launch option `WINEDLLOVERRIDES="dinput8.dll=n,b" %command%`.
2. **Settings → Game data → Resident Evil Requiem → Install Lua script** (or
   `kludgekit re9 install [FOLDER]`).
3. Play; the board goes back to your profile three seconds after the file stops changing.

The board: Grace's cold blue-teal, breathing faster as her health drops, or Leon's warm
amber-steel; WASD white; R crimson on an empty magazine, amber when low, green after a reload;
the health border, a crimson flash when hit, a green wash when you heal and the crimson fade
when you die; cutscenes, menus, scene changes and the pause dim it. The script reads health and
death, the loaded magazine, the pause, scene changes and cutscenes through names other Requiem
tools use. Who's playing is a guess (the player's character id or object name) until it's seen
working: REFramework's menu shows what the script found, and
`reframework/data/kludgekit_re9_fields.txt` lists the player's real names to put it right.
`kludgekit re9 preview SCENE [SECONDS]` prints a frame (`grace`, `leon`, `caution`, `danger`,
`empty-mag`, `reload`, `damage`, `heal`, `death`).

## Deus Ex (2000)

Deus Ex lights the board in three layers. The first is UNATCO steel-blue at about a quarter
brightness. It turns to a shimmering indigo while you're cloaked, pulses amber when enemies are
searching and goes crimson when they're hostile. In a conversation or the data vault it's
terminal cyan-green with a rolling scanline.

The second layer is the keys:

- 1–0 show your belt: white-blue weapons, amber tools, emerald medkits and orange-red grenades.
- Q, E, Z and X pulse cyan while augmentations are on, and amber under 15 bioelectric energy.
- R strobes crimson on an empty clip or a reload.

The third layer is effects:

- a crimson bleed from the edges when you're hit;
- a heartbeat on the edges while your head or torso is under a quarter;
- the bottom row red while your legs are;
- a toxic green-yellow drift while you're poisoned or gassed;
- an emerald wash when you heal and a cyan surge when you recharge;
- a gold-cyan sweep along the home row on a skill upgrade;
- a slow crimson fade when you die.

The game's state comes from KludgeKitGSI, a small UnrealScript package in `extras/deus_ex/`. It
reads JC's state ten times a second and sends it as JSON to UDP `127.0.0.1:41976`. If it can't
open the socket, it writes `KKGSI:` lines to the game's log, which KludgeKit follows while the
game runs. That's `System/DeusEx.log` for the original `DeusEx.exe` (through Proton), or
`~/.config/DXEngine/DXE-Log-LastRun.txt` for
[Port Ex Machina](https://github.com/JuggyMcNutty/port-ex-machina), the native Linux port
(its `DXEngine` runs the same package). Anything else can also write the same JSON to `/dev/shm/deusex_gsi.json`.
Nothing is read from the game's memory. Without the package, a running game still shows the
UNATCO base.

The package has to be compiled once with the Deus Ex SDK's `ucc make`. The steps are in
`extras/deus_ex/README.md`. **Settings → Game data → Deus Ex** (or
`kludgekit deusex sources [FOLDER]`) copies the sources into the game folder and shows how far
setup has got. Setting `DefaultGame=KludgeKitGSI.KKGame` in `DeusEx.ini` turns it on: KKGame is
the stock single-player game plus the sender (`ServerActors` only start on a multiplayer server). The package hasn't been compiled or tried
in the game yet, so expect to fix a thing or two on the first build.

`kludgekit deusex preview SCENE [SECONDS]` prints a frame. The scenes are `unatco`, `cloaked`,
`searching`, `hostile`, `datavault`, `low-energy`, `empty-clip`, `poisoned`, `damaged`,
`low-hp`, `bio-recharge`, `skill-upgrade` and `death`.

## Game lighting

**Settings → Game data → Show game data on the keys** (on by default) is all there is to it:
while a supported game runs, its lighting comes on by itself over whichever profile is on, and
goes when the game closes. Nothing to link or switch.

## Online games and anti-cheat

KludgeKit gets game data in only two ways, and keeps them apart:

1. **The game sends it** (safe in any game). Counter-Strike 2 and Dota 2 have Valve's official
   game state integration: the game POSTs its state to an address named in a
   `gamestate_integration_*.cfg` file. **Settings → Game data → Counter-Strike 2 → Write config to
   CS2** (or `kludgekit gsi setup`, which also does Dota 2) writes `gamestate_integration_kludgekit.cfg`
   into the game's cfg folder, pointing at `127.0.0.1:47664` (the port is in the same section) with
   a token only this install knows; KludgeKit listens on this computer only and ignores posts
   without the token. Restart the game afterwards (and write the config again after changing the
   port). If CS2 isn't found, a copy is saved in KludgeKit's config folder, and **Copy config text**
   (or `kludgekit gsi config`) gives the text to paste in yourself. Dota 2 also needs
   `-gamestateintegration` in its Steam launch options. The section shows whether CS2 is sending,
   with your team and health; `kludgekit gsi status` says the same.
   - CS2, in three layers drawn 60 times a second, over the whole board:
     1. **Team:** steel blue (CT) or warm amber (T) at about a quarter, in a slow breathing
        wave during freeze time.
     2. **Keys:** WASD white; R pulsing red when the magazine is under a quarter; E cyan while you
        carry a defuse kit; 4 in your grenade's colour (red HE, white flash, grey smoke, orange
        molotov, green decoy), dark without one; 5 (the C4's slot) pulsing red-orange while you
        carry the bomb.
     3. **Events over the board:** the C4 timer as rings pulsing out from the middle, faster as
        the 40 s run down, closing in on the middle for the last 10 s; cyan while you have a kit
        and can still defuse, solid red once it's too late (under 5 s with a kit, 10 s without).
        White while you're flashed, flickering fire on the bottom row while you burn, a ripple from
        the middle on a kill, a crosshair through the middle on a headshot, a wave of team colour
        rising when your team wins the round, a red edge when you take damage.
     The bomb clock runs smoothly between the game's posts and follows its own countdown. While
     you're dead or spectating, only the team colour, the bomb and round wins show; in the menu
     nothing. 15 seconds after the last post (leaving a match, closing CS2) the board goes back to
     your profile. Reactive keys stay on top. `kludgekit gsi preview bomb` (and `live-ct`,
     `freeze-t`, `low-ammo`, `bomb-kit`, `bomb-late`, `flashed`, `burning`, `kill`, `headshot`,
     `win`, `damage`, `dead`, `bomb-carrier`) prints a frame.
   - Dota 2: health on 1–0, mana on the Z row, abilities on Q W E D F (R the ultimate): teal when
     ready, dark red on cooldown; the board pulses dim red while you're dead.
   Slay the Spire's CommunicationMod works the same way (the game starts KludgeKit and sends it
   its state).
2. **Reading memory, only for a fixed list of games checked to have no anti-cheat** (single-player,
   or co-op without anti-cheat), each with its own reader: `bio4.exe`, `soh.elf`,
   `soh.appimage` and `soh`, built into the program. The check sits in front of every memory and
   memory-map read, so any other program is refused before anything is opened, and there are no
   custom addresses or settings that could point it at another game. A game goes on the list
   only when it has no anti-cheat and its data can be found reliably (a C program with a stable
   layout, like these); otherwise it needs the game to send its state (1).

Games with anti-cheat and neither (Path of Exile 2, for example) get nothing read from them at all. Set up
a profile yourself with reactive keys (Flask timers on your flask keys, Hold spotlight on
modifiers, Heatmap on skills), which only use your keyboard's own key reports, and link it to the
game's program on the Game tab (for Path of Exile 2 on Steam, `PathOfExileSteam.exe`) so it
switches on while the game runs.

## Applying

Edits only change the preview until you apply them, and applying never switches the keyboard to
another profile:

- On the profile the keyboard is showing (the header says **Applied ✓** or **● Apply
  changes**), Apply saves your changes and sends them to the keyboard.
- On any other profile, the buttons say **Save**: your changes are saved, and the keyboard keeps
  showing what it shows (the header names it). The profile appears with your changes when its
  game has focus or when you make it ★ active.
- Double-clicking a profile in the list, or **Use this profile**, is how you switch: it makes the
  profile active and sends it.

KludgeKit remembers which profile was last sent and keeps a fingerprint of the lighting and key
settings the keyboard last accepted, whether from the app, the helper (game switching) or the
command line.

## Exact colours

On **Per-key colours**, type or paste a hex code (`#ff8800`, `ff8800` or `#f80`) next to the
paint colour, or open **Exact colours** and paste a colour map:

```json
{"Esc": "#ff0000", "Q": "#00ff88", "Space": [0, 128, 255]}
```

Keys can be named by id or keycap label, and a whole profile file works too. **Copy current
colours** gives you the map of the profile you're editing. From the command line:
`kludgekit colors export > mine.json` and `kludgekit colors import mine.json --apply`.

## Importing a profile

**Import** under the profile list (or `kludgekit profile import FILE`) adds a whole profile from JSON:

```json
{
  "name": "Metroid Prime",
  "match": { "window_class": "PrimeRecomp", "title_contains": "Metroid Prime" },
  "lighting": {
    "mode": "per_key",
    "base_color": "#140905",
    "reactive": { "enabled": true, "effect": "ripple", "color": "#39FF14", "fade_ms": 550 },
    "keys": { "W": "#FF5A00", "LeftShift": "#FF5A00" }
  }
}
```

- **name** (required, up to 40 characters).
- **match** (optional): `window_class` and/or `title_contains` (both must match when both are
  given; case doesn't matter), `process` (a name or a list), `steam_app_id` (a number or a list).
  Window rules work with KDE focus switching, which importing turns on.
- **lighting**: `mode` is `per_key`, `off` or an effect (`kludgekit modes`); `base_color` fills
  every key you don't list (required for `per_key`); optional `brightness` and `speed` (0 to 15)
  and `direction` (0 to 3).
- **lighting.reactive** (optional): `effect` is `flash`, `ripple`, `crosshair`, `heatmap`,
  `sparkle`, `latch` or `cooldown`; `fade_ms` is 50 to 3000; `decay_ms` (heatmap) 200 to 10000;
  `cooldown_s` 0.5 to 600; `enabled` defaults to true.
- **lighting.keys** values are a colour, or `{"base": "#FF5A00", "reactive": …}` where
  `reactive` is a colour, `null` (the key never triggers), `"inherit"` (the profile's), or
  `{"color": "#00E5FF", "style": "latch", "cooldown_s": 8}` (any part; a cooldown time on its
  own makes it a cooldown key). Either `base` or `reactive` can be left out.
- **lighting.mode** can also be `fire`, `audio` or `network`.
- Keys are named by key ids (`LShift`, `Caps`) or common names (`LeftShift`, `LeftCtrl`,
  `CapsLock`, `Escape`, `KEY_W`, `KeyW`, `Digit1`, `[`). Colours are `#RRGGBB` in any case.

Every problem in the file is listed at once and nothing changes until it's all valid. A profile
with the same name is never overwritten: press **Replace it** (or add `--replace`) to update its
lighting, colours, reactive keys and links. Its key remaps, notes and macros stay.

### The key-list format

The importer also takes a simpler layout, one entry per key with its own style (times in seconds):

```json
{
  "name": "Path of Exile 2",
  "processes": ["PathOfExileSteam.exe", "PathOfExile.exe"],
  "base_layer": {"color": "#260D10", "brightness": 15},
  "keys": {
    "1": {"style": "flask", "label": "Life Flask", "color": "#EF4444", "duration": 2.5, "recharge_countdown": false},
    "E": {"style": "flask", "label": "Curse", "color": "#A855F7", "duration": 0.5, "recharge_countdown": true, "cooldown": 4.0},
    "Q": {"style": "heatmap", "color": "#8B5CF6", "hot_color": "#F43F5E"},
    "W": {"style": "static", "color": "#475569", "brightness": 25},
    "Space": {"style": "hold_spotlight", "color": "#E0F2FE"},
    "X": {"style": "reactive", "color": "#F59E0B", "fade": 0.6}
  }
}
```

- `processes`: switch to this profile while one of these programs runs.
- `base_layer`: the colour of every key not listed; `brightness` is the keyboard's brightness
  step, 0–15 (a larger number is read as a percentage).
- `static`: a fixed colour (`brightness` here is a percentage of it); the key doesn't react.
- `flask`: lights in its colour and drains over `duration`; with `recharge_countdown` it then
  counts down `cooldown` before it can be used again.
- `heatmap`: heats up with presses, towards `hot_color`.
- `hold_spotlight`: glows while held, the rest of the board dims.
- `reactive`: flashes and fades over `fade` (keys of this style share one fade time).
- Any other KludgeKit style by name (`ripple`, `crosshair`, `sparkle`, `latch`, `cooldown`).
- `label`: the key's note, shown on the keyboard picture.

Keys not listed show the base colour and don't react. `Ctrl`, `Alt` and `Shift` mean the left
ones. The package has this profile as `example-poe2-profile.json`.

## Layout files

Each keyboard model is described by a JSON layout file: key positions, labels, key-map slots and
LED numbers. The built-in ones are in [`layouts/`](layouts/). To work on a new model, put a file in
`~/.config/kludgekit/layouts/` and check it with `kludgekit layouts`. A file there can add a model
but never replaces a built-in one.

To try a layout without the keyboard, use **Settings → Test a layout**, or run
`KLUDGEKIT_SIMULATE=<layout id> kludgekit`. The simulation shows "Simulated" in the connection bar
and never touches a keyboard: what it "sends" is only recorded, and its profiles are kept in
`~/.config/kludgekit/simulated/<layout id>/`, apart from your real ones. The connection bar shows
the model, its USB ID, and **Verified** (checked on a real keyboard, like the RK61 `0c45:8016`) or
**Experimental**.

## Build from source

Needs [Rust](https://rustup.rs) (1.95 or newer) and a C linker:

```sh
# Debian/Ubuntu: sudo apt install build-essential git   Fedora: sudo dnf install gcc git   Arch: sudo pacman -S base-devel git
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y && source ~/.cargo/env
git clone https://github.com/777elysium/k61-keyboard-linux
cd k61-keyboard-linux
sh install.sh      # builds, installs to ~/.local/bin and adds KludgeKit to your app menu
```

On immutable distributions (Bazzite, Silverblue and similar), run those steps inside a Distrobox
container (`distrobox create -n kk-build -i registry.fedoraproject.org/fedora:latest && distrobox enter kk-build`).
Your home folder is shared, so the app installs for your normal desktop.

Other build commands: `cargo test` runs the tests (including golden tests that pin the exact bytes
sent to the RK61), and `sh build-appimage.sh` builds the AppImage.

## Good to know

- **Start with the computer** (Settings, on by default) runs the helper at login. It applies your
  profile at login and when the keyboard is plugged in, and runs macros, game switching, idle
  dimming and the tray icon. It only starts writing at login once you've applied something from
  KludgeKit, so a fresh install never changes lighting you haven't chosen. Desktops without XDG
  autostart (i3, sway, Hyprland): add `exec kludgekit service` to your config.
- The tray icon: click to open the app, right-click to switch profiles or **Quit KludgeKit**, which
  closes the window and stops the helper (it starts again at your next login). Closing just the
  window keeps the helper running. Opening KludgeKit while it's open brings the open window
  forward instead of starting another one. On GNOME it needs the
  AppIndicator extension (already included on Bazzite).
- Settings and profiles live in `~/.config/kludgekit/` (profiles are plain JSON in `profiles/`).
- Every lighting change is saved in the keyboard's memory, so the app avoids rapid writes: only on
  Apply, at login or plug-in, when a game starts or stops, or when idle dimming kicks in.
- The app never sends firmware commands. Keys acting up? **Keys → Reset all keys**. Full factory
  reset: hold Fn + Space for 3 seconds.
- Command line: `kludgekit --help`.
- Fn-layer remapping isn't possible yet: the keyboard handles Fn internally and its Fn-layer
  format isn't known.

## License

[MIT](LICENSE) © 2026 Elysium777
