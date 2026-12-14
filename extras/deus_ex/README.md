# KludgeKitGSI for Deus Ex (2000)

A small UnrealScript package that sends JC Denton's state to KludgeKit for keyboard lighting.
Ten times a second it reads the player (health by body part, bioelectric energy, augmentations,
the belt, the weapon's clip, poison and gas, conversations and the data vault, and whether
nearby enemies are searching or attacking) and sends one line of JSON to `127.0.0.1:41976`
over UDP. It only reads; nothing in the game changes. If the game's network package (IpDrv)
can't open the socket, it writes the same line to `DeusEx.log` instead (prefixed `KKGSI:`,
only when something changed), and KludgeKit follows the log.

These two `.uc` files are source: they need compiling once with the Deus Ex SDK's `UCC`. They
haven't been compiled or tried in the game yet, so the first build may need a fix or two.

## Build

1. Install the Deus Ex SDK (the official "Deus Ex SDK v1112f", or the Editing Pack in the
   Deus Ex Community Update) into the game folder.
2. Make `<Deus Ex>/KludgeKitGSI/Classes/` and copy `KludgeKitGSI.uc` and `KludgeKitLink.uc`
   into it.
3. In `<Deus Ex>/System/DeusEx.ini`, section `[Editor.EditorEngine]`, add after the other
   `EditPackages=` lines:

   ```ini
   EditPackages=KludgeKitGSI
   ```

4. In `<Deus Ex>/System`, run `ucc make` (on Linux through Proton or Wine:
   `wine ucc.exe make` with the game's prefix). It writes `System/KludgeKitGSI.u`. Delete an
   older `KludgeKitGSI.u` first when rebuilding.

## Turn it on

In `<Deus Ex>/System/DeusEx.ini`, section `[DeusEx.DeusExGameEngine]`, add:

```ini
ServerPackages=KludgeKitGSI
ServerActors=KludgeKitGSI.KludgeKitGSI
```

The game then starts the sender on every map, single player included. To turn it off, remove
the two lines (or put a `;` before them).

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
