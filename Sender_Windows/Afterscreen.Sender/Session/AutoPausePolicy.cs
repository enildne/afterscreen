namespace Afterscreen.Sender.Session;

/// <summary>
/// When the auto-connect pause that follows a receiver's Bye ends. The receiver may restart without ever leaving the Bonjour list
/// (a few seconds of silence is shorter than the two missed scans it takes to drop out), so "it left the list" is not enough:
/// a receiver that comes back as a new run (another port, address or name) ends the pause too.
/// </summary>
public static class AutoPausePolicy
{
    /// <summary>What identifies one run of a receiver: its name, its port (new on every restart) and its addresses.</summary>
    public static string Signature(DiscoveredReceiver r) =>
        r.Name + "|" + r.Port + "|" + string.Join(",", r.Addresses.OrderBy(a => a, StringComparer.Ordinal));

    /// <summary>
    /// True when the pause is over. <paramref name="target"/> is the receiver auto-connect would pick now (null: not listed).
    /// <paramref name="pausedSignature"/> is the run the pause was set for; null when the user paused (Disconnect), which
    /// only ends by the receiver leaving the list.
    /// </summary>
    public static bool Ended(DiscoveredReceiver? target, string? pausedSignature) =>
        target is null || (pausedSignature is not null && Signature(target) != pausedSignature);
}
