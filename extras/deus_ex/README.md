# KludgeKitGSI for Deus Ex (2000)

A small UnrealScript package that sends JC Denton's state to KludgeKit for keyboard lighting.
Ten times a second it reads the player (health by body part, bioelectric energy, augmentations,
the belt, the weapon's clip, poison and gas, conversations and the data vault, and whether
nearby enemies are searching or attacking) and sends one line of JSON to `127.0.0.1:41976`
over UDP. It only reads; nothing in the game changes. If the game's network package (IpDrv)
can't open the socket, it writes the same line to `DeusEx.log` instead (prefixed `KKGSI:`,
only when something changed), and KludgeKit follows the log.

It works with the original game (`DeusEx.exe`, natively on Windows or through Proton) and with
[Port Ex Machina](https://github.com/JuggyMcNutty/port-ex-machina), the native Linux port
(DXEngine): DXEngine runs the game's UnrealScript packages, this one included, and has the
original's `UdpLink`.

These three `.uc` files are source: they need compiling once with the Deus Ex SDK's `UCC`. They
haven't been compiled or tried in the game yet, so the first build may need a fix or two.

## Build

1. Install the Deus Ex SDK (the official "Deus Ex SDK v1112f", or the Editing Pack in the
   Deus Ex Community Update) into the game folder.
2. Make `<Deus Ex>/KludgeKitGSI/Classes/` and copy the three `.uc` files into it (KludgeKit's
   Settings → Game data → Deus Ex → Copy UnrealScript sources does this).
3. In `<Deus Ex>/System/DeusEx.ini`, section `[Editor.EditorEngine]`, add after the other
   `EditPackages=` lines:

   ```ini
   EditPackages=KludgeKitGSI
   ```

4. In `<Deus Ex>/System`, run `ucc make` (on Linux through Wine or Proton:
   `wine ucc.exe make` with the game's prefix). It writes `System/KludgeKitGSI.u`. Delete an
   older `KludgeKitGSI.u` first when rebuilding. DXEngine has no script compiler, so this step
   needs the original `ucc.exe` even if you play on Port Ex Machina; the `.u` it makes is the
   same for both.

## Turn it on

In `<Deus Ex>/System/DeusEx.ini`, section `[Engine.Engine]`, change the `DefaultGame=` line to:

```ini
DefaultGame=KludgeKitGSI.KKGame
```

(It was `DefaultGame=DeusEx.DeusExGameInfo`.) KKGame is Deus Ex's own single-player game with
one addition: it starts the sender when a map begins. A `ServerActors=` line wouldn't do,
because the engine only starts those on a multiplayer server.

Things to know:

- Start a new game, or load a save, after the change. Maps already in a save keep the game
  class they were saved with, so on an old save the sender starts on the next new map.
- Saves made with it name `KludgeKitGSI.KKGame`, so keep `KludgeKitGSI.u` in `System` while
  you have them. To turn the sender off, put `DefaultGame=DeusEx.DeusExGameInfo` back.
- A mod that sets its own `DefaultGame` (or a map that names its own game) won't start it.
- The log says `KKGSI: sending to 127.0.0.1:41976` when it starts: `System/DeusEx.log` for the
  original, `~/.config/DXEngine/DXE-Log-LastRun.txt` for Port Ex Machina.

## What it sends

```json
{"game":"deusex","map":"01_NYC_UNATCOIsland","health_head":100,"health_torso":100,
 "health_legs":100,"bio_energy":80,"max_bio_energy":100,"alert_state":"Unaware",
 "cloaked":false,"in_datavault_or_convo":false,"poisoned_or_gassed":false,
 "weapon_ammo":6,"is_melee":false,"is_reloading":false,
 "belt_slots":["Weapon","Weapon","Tool","Medkit","Empty","Empty","Grenade","Empty","Tool","Empty"],
 "active_augs_count":1,"skill_levels":12,"dead":false}
```

- `health_legs` is the weaker leg; `weapon_ammo` is the rounds left in the clip (-1 with a
  melee weapon or nothing in hand).
- `alert_state`: `Hostile` when an enemy within about 60 metres is attacking JC, `Searching`
  when one is seeking or raising the alarm, else `Unaware`.
- `cloaked`: Cloak or Radar Transparency is on.
- `in_datavault_or_convo`: a conversation, or a menu like the data vault, is open.
- `skill_levels`: all skill levels added up (it rises when you upgrade a skill).
