//=============================================================================
// KludgeKitLink: the UDP socket KludgeKitGSI sends through (127.0.0.1:41976).
// https://github.com/777elysium/kludgekit  (MIT licence)
//=============================================================================
class KludgeKitLink extends UdpLink;

var IpAddr Target;

function bool Open()
{
	if (BindPort() == 0)
		return false;
	// 127.0.0.1, written out (as IpDrv's own UdpBeacon writes its address)
	Target.Addr = 2130706433;
	Target.Port = 41976;
	return true;
}

function SendLine(string Line)
{
	SendText(Target, Line);
}

defaultproperties
{
	bHidden=True
	RemoteRole=ROLE_None
}
