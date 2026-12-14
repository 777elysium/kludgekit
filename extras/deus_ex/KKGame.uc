//=============================================================================
// KKGame: Deus Ex's own single-player game, plus KludgeKitGSI on every map.
// https://github.com/777elysium/kludgekit  (MIT licence)
//
// DeusEx.ini's [Engine.Engine] DefaultGame names it. It changes nothing in how the game plays:
// it only spawns the KludgeKitGSI reporter when a map begins. (ServerActors would only start on
// a multiplayer server, not in single player.)
//=============================================================================
class KKGame extends DeusExGameInfo;

function PostBeginPlay()
{
	local KludgeKitGSI G;
	local bool bHave;

	Super.PostBeginPlay();
	foreach AllActors(class'KludgeKitGSI', G)
		bHave = true;
	if (!bHave)
		Spawn(class'KludgeKitGSI');
}
