//=============================================================================
// KludgeKitGSI: sends JC Denton's state to KludgeKit (keyboard lighting).
// https://github.com/777elysium/kludgekit  (MIT licence)
//
// Spawned on every map by KKGame, the game class DeusEx.ini's DefaultGame names (see README.md
// next to this file). Ten times a second it reads the player and sends one JSON line as a UDP
// datagram to 127.0.0.1:41976.
// It only reads: nothing in the game is changed. If the UDP link can't be opened (no IpDrv), it
// writes the same line to DeusEx.log instead, prefixed "KKGSI:", only when something changed.
//=============================================================================
class KludgeKitGSI extends Actor;

var KludgeKitLink Link;
// not saved: after a saved game loads, the socket is opened again
var transient bool bOpened;
var transient bool bLinkOK;
var string LastLine;
var float SinceLog;

function PostBeginPlay()
{
	Super.PostBeginPlay();
	SetTimer(0.1, true);
}

function OpenLink()
{
	bOpened = true;
	if (Link != None)
		Link.Destroy();
	Link = Spawn(class'KludgeKitLink');
	bLinkOK = (Link != None) && Link.Open();
	if (bLinkOK)
		Log("KKGSI: sending to 127.0.0.1:41976");
	else
		Log("KKGSI: no UDP link, writing the state to the log instead");
}

function DeusExPlayer FindPlayer()
{
	local DeusExPlayer P, Found;

	foreach AllActors(class'DeusExPlayer', P)
	{
		Found = P;
		break;
	}
	return Found;
}

function string B(bool V)
{
	if (V)
		return "true";
	return "false";
}

// What a belt item is: Weapon, Tool, Medkit or Grenade.
function string BeltKind(Inventory Item)
{
	if (Item.IsA('WeaponLAM') || Item.IsA('WeaponGasGrenade') || Item.IsA('WeaponEMPGrenade') || Item.IsA('WeaponNanoVirusGrenade'))
		return "Grenade";
	if (Item.IsA('DeusExWeapon'))
		return "Weapon";
	if (Item.IsA('MedKit'))
		return "Medkit";
	return "Tool";
}

// Pawns after the player: Hostile if one is attacking, Searching if one is looking.
function string AlertState(DeusExPlayer Player)
{
	local ScriptedPawn P;
	local string State;

	State = "Unaware";
	foreach RadiusActors(class'ScriptedPawn', P, 4000, Player.Location)
	{
		if (P.Health > 0)
		{
			if (P.IsInState('Attacking') && P.Enemy == Player)
				State = "Hostile";
			else if (State != "Hostile" && (P.IsInState('Seeking') || P.IsInState('Alerting')))
				State = "Searching";
		}
	}
	return State;
}

function Timer()
{
	local DeusExPlayer Player;
	local DeusExWeapon W;
	local Inventory Item;
	local Augmentation Aug;
	local Skill S;
	local string Belt[10];
	local string Line;
	local int I, Augs, Skills, Ammo, Legs;
	local bool bCloak, bMenu, bMelee, bReload, bDead;

	if (!bOpened)
		OpenLink();
	Player = FindPlayer();
	if (Player == None)
		return;

	for (I = 0; I < 10; I++)
		Belt[I] = "Empty";
	for (Item = Player.Inventory; Item != None; Item = Item.Inventory)
		if (Item.bInObjectBelt && Item.beltPos >= 0 && Item.beltPos < 10)
			Belt[Item.beltPos] = BeltKind(Item);

	if (Player.AugmentationSystem != None)
	{
		for (Aug = Player.AugmentationSystem.FirstAug; Aug != None; Aug = Aug.next)
			if (Aug.bIsActive)
			{
				Augs++;
				if (Aug.IsA('AugCloak') || Aug.IsA('AugRadarTrans'))
					bCloak = true;
			}
	}
	if (Player.SkillSystem != None)
		for (S = Player.SkillSystem.FirstSkill; S != None; S = S.next)
			Skills += S.CurrentLevel;

	W = DeusExWeapon(Player.Weapon);
	Ammo = -1;
	bMelee = true;
	if (W != None && !W.bHandToHand && W.ReloadCount > 0)
	{
		bMelee = false;
		Ammo = W.AmmoLeftInClip();
		bReload = W.IsInState('Reload');
	}

	bMenu = Player.InConversation();
	if (DeusExRootWindow(Player.rootWindow) != None && DeusExRootWindow(Player.rootWindow).GetTopWindow() != None)
		bMenu = true;
	bDead = Player.IsInState('Dying') || Player.Health <= 0;
	Legs = Min(Player.HealthLegLeft, Player.HealthLegRight);

	Line = "{\"game\":\"deusex\""
		$ ",\"map\":\"" $ Level.Outer.Name $ "\""
		$ ",\"health_head\":" $ Player.HealthHead
		$ ",\"health_torso\":" $ Player.HealthTorso
		$ ",\"health_legs\":" $ Legs
		$ ",\"bio_energy\":" $ int(Player.Energy)
		$ ",\"max_bio_energy\":" $ int(Player.EnergyMax)
		$ ",\"alert_state\":\"" $ AlertState(Player) $ "\""
		$ ",\"cloaked\":" $ B(bCloak)
		$ ",\"in_datavault_or_convo\":" $ B(bMenu)
		$ ",\"poisoned_or_gassed\":" $ B(Player.poisonCounter > 0 || Player.drugEffectTimer > 0)
		$ ",\"weapon_ammo\":" $ Ammo
		$ ",\"is_melee\":" $ B(bMelee)
		$ ",\"is_reloading\":" $ B(bReload)
		$ ",\"belt_slots\":[\"" $ Belt[0] $ "\",\"" $ Belt[1] $ "\",\"" $ Belt[2] $ "\",\"" $ Belt[3] $ "\",\""
			$ Belt[4] $ "\",\"" $ Belt[5] $ "\",\"" $ Belt[6] $ "\",\"" $ Belt[7] $ "\",\"" $ Belt[8] $ "\",\"" $ Belt[9] $ "\"]"
		$ ",\"active_augs_count\":" $ Augs
		$ ",\"skill_levels\":" $ Skills
		$ ",\"dead\":" $ B(bDead)
		$ "}";

	if (bLinkOK)
		Link.SendLine(Line);
	else
	{
		SinceLog += 0.1;
		if (Line != LastLine && SinceLog >= 0.25)
		{
			Log("KKGSI:" $ Line);
			LastLine = Line;
			SinceLog = 0;
		}
	}
}

defaultproperties
{
	bHidden=True
	bAlwaysRelevant=True
	RemoteRole=ROLE_None
}
