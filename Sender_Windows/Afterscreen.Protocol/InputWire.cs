namespace Afterscreen.Protocol;

/// <summary>
/// Keyboard and mouse sharing, as InputEvent (0x2A, sender to receiver) and InputControl (0x2B, both ways).
/// Both ride the cursor channel and go only to a receiver whose welcome has <c>inputInjection</c>.
/// Each payload ends with <c>u32 seq, u8[16] tag</c> (see <see cref="InputAuth"/>); the layouts here are what comes before.
/// Little-endian; payload = u8 kind, then the fields. The byte layout is the Mac README's "Input sharing".
/// </summary>
public static class InputModifiers
{
    public const byte Shift = 1;
    public const byte Control = 2;
    /// <summary>Alt (Option on a Mac).</summary>
    public const byte Alt = 4;
    /// <summary>Meta (Command on a Mac, Windows, Super).</summary>
    public const byte Meta = 8;
    public const byte CapsLock = 16;
    /// <summary>The four a hotkey may use, and the ones held back while input switches.</summary>
    public const byte Chord = Shift | Control | Alt | Meta;
}

/// <summary>The sender's screen edge input leaves by (wire values 0 right, 1 left, 2 top, 3 bottom).</summary>
public enum InputSide : byte
{
    Right = 0,
    Left = 1,
    Top = 2,
    Bottom = 3,
}

public static class InputSideExtensions
{
    /// <summary>Right and left edges run down; top and bottom run across.</summary>
    public static bool RunsVertically(this InputSide side) => side is InputSide.Right or InputSide.Left;

    public static InputSide Opposite(this InputSide side) => side switch
    {
        InputSide.Right => InputSide.Left,
        InputSide.Left => InputSide.Right,
        InputSide.Top => InputSide.Bottom,
        _ => InputSide.Top,
    };

    /// <summary>The receiver's edge for input leaving by this one: right and left meet across, top and bottom keep to the same side.</summary>
    public static InputSide Arrival(this InputSide side) => side.RunsVertically() ? side.Opposite() : side;

    /// <summary>Itself when it is right or left, else right.</summary>
    public static InputSide LeftOrRight(this InputSide side) => side.RunsVertically() ? side : InputSide.Right;
}

/// <summary>What the receiver does as input moves, as the sender asks (the optional flags byte of InputControl.Mode).</summary>
public static class InputOptionFlags
{
    /// <summary>A short notice on the receiver's stream when input arrives or leaves.</summary>
    public const byte Notice = 1;
    /// <summary>The stream comes to the front whenever input leaves the receiver.</summary>
    public const byte Raise = 2;
    /// <summary>The receiver answers a release with where its pointer was.</summary>
    public const byte Pointer = 4;
}

/// <summary>One keyboard or mouse event from the sender's own devices (HID usages, modifier bits, points).</summary>
public abstract record InputEvent
{
    /// <summary>Relative, in points of the sender's screen; +x right, +y down.</summary>
    public sealed record Move(float Dx, float Dy) : InputEvent;

    /// <summary>0 left, 1 right, 2 middle, 3 back, 4 forward.</summary>
    public sealed record Button(byte Which, bool Down, byte ClickCount) : InputEvent;

    /// <summary>+Dy up, +Dx left; Continuous: pixels (points), else wheel notches.</summary>
    public sealed record Scroll(int Dx, int Dy, bool Continuous) : InputEvent;

    /// <summary>Usage: HID Keyboard/Keypad page 0x07, never a modifier key (E0 to E7); 0 for a key without one.</summary>
    public sealed record Key(ushort Usage, bool Down, byte Modifiers, bool AutoRepeat) : InputEvent;

    /// <summary>Modifiers changed alone.</summary>
    public sealed record ModifiersChanged(byte Held) : InputEvent;
}

/// <summary>Where the keyboard and mouse are.</summary>
public abstract record InputControl
{
    public enum Reason : byte
    {
        Edge = 0,
        Hotkey = 1,
        /// <summary>A click on the receiver's window.</summary>
        Click = 2,
        /// <summary>The receiver's menu.</summary>
        Menu = 3,
        /// <summary>Silence from the sender, or a lost permission.</summary>
        Timeout = 4,
    }

    /// <summary>Sender to receiver: input is on the receiver now. Y: 0..1 along the edge crossed; null from a hotkey.</summary>
    public sealed record Enter(float? Y, Reason Why, byte Modifiers) : InputControl;

    /// <summary>Receiver to sender: input goes back.</summary>
    public sealed record Leave(float? Y, Reason Why) : InputControl;

    /// <summary>Sender to receiver: lift every key and button held.</summary>
    public sealed record Release : InputControl;

    /// <summary>Sender to receiver once a second while the receiver has input; the receiver answers each.</summary>
    public sealed record Keepalive : InputControl;

    /// <summary>Mode 0 off, 1 edge, 2 click + hotkey, 3 hotkey only; Flags: <see cref="InputOptionFlags"/>.</summary>
    public sealed record Mode(byte Value, InputSide Side, byte Flags = 0) : InputControl;

    /// <summary>Where a pointer is on the stream's picture, 0..1 across and down, in both directions (see the README).</summary>
    public sealed record Position(float X, float Y) : InputControl;

    /// <summary>
    /// Sender to receiver (kind 7): the hotkey while the receiver routes this sender's input on to another sender. Lifts nothing
    /// there; the receiver moves input on to the next place in its cycle.
    /// </summary>
    public sealed record Cycle : InputControl;

    /// <summary>
    /// Receiver to sender (kind 8): non-zero, the receiver routes this sender's input on to another sender; zero, it plays here.
    /// </summary>
    public sealed record Hub(byte Away) : InputControl;
}

public static class InputWire
{
    public static byte[] Encode(InputEvent e)
    {
        var w = new ByteWriter(16);
        switch (e)
        {
            case InputEvent.Move m:
                w.U8(1); w.F32(m.Dx); w.F32(m.Dy);
                break;
            case InputEvent.Button b:
                w.U8(2); w.U8(b.Which); w.U8(b.Down ? (byte)1 : (byte)0); w.U8(b.ClickCount);
                break;
            case InputEvent.Scroll s:
                w.U8(3); w.U32(unchecked((uint)s.Dx)); w.U32(unchecked((uint)s.Dy)); w.U8(s.Continuous ? (byte)1 : (byte)0);
                break;
            case InputEvent.Key k:
                w.U8(4); w.U16(k.Usage); w.U8(k.Down ? (byte)1 : (byte)0); w.U8(k.Modifiers); w.U8(k.AutoRepeat ? (byte)1 : (byte)0);
                break;
            case InputEvent.ModifiersChanged m:
                w.U8(5); w.U8(m.Held);
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(e));
        }
        return w.ToArray();
    }

    public static InputEvent DecodeEvent(ReadOnlySpan<byte> data)
    {
        var r = new ByteReader(data);
        switch (r.U8())
        {
            case 1:
            {
                var dx = r.F32();
                var dy = r.F32();
                // A NaN or infinite move would ruin the receiver's pointer position for good
                if (!float.IsFinite(dx) || !float.IsFinite(dy)) throw new FramingException("input move");
                return new InputEvent.Move(dx, dy);
            }
            case 2: return new InputEvent.Button(r.U8(), r.U8() != 0, r.U8());
            case 3: return new InputEvent.Scroll(unchecked((int)r.U32()), unchecked((int)r.U32()), r.U8() != 0);
            case 4: return new InputEvent.Key(r.U16(), r.U8() != 0, r.U8(), r.U8() != 0);
            case 5: return new InputEvent.ModifiersChanged(r.U8());
            case var kind: throw new FramingException($"input event {kind}");
        }
    }

    /// <summary>No position: NaN on the wire, as the Mac writes it (0x7FC00000; .NET's own float.NaN has the sign bit set).</summary>
    private static void PutPosition(ByteWriter w, float? y) =>
        w.U32(y is { } v ? BitConverter.SingleToUInt32Bits(v) : 0x7FC00000u);

    private static float? Unposition(float y) => float.IsFinite(y) ? Math.Min(1, Math.Max(0, y)) : null;

    public static byte[] Encode(InputControl c)
    {
        var w = new ByteWriter(10);
        switch (c)
        {
            case InputControl.Enter e:
                w.U8(1); PutPosition(w, e.Y); w.U8((byte)e.Why); w.U8(e.Modifiers);
                break;
            case InputControl.Leave l:
                w.U8(2); PutPosition(w, l.Y); w.U8((byte)l.Why);
                break;
            case InputControl.Release:
                w.U8(3);
                break;
            case InputControl.Keepalive:
                w.U8(4);
                break;
            case InputControl.Mode m:
                w.U8(5); w.U8(m.Value); w.U8((byte)m.Side);
                // Only when set: what an older receiver reads is unchanged
                if (m.Flags != 0) w.U8(m.Flags);
                break;
            case InputControl.Position p:
                w.U8(6); w.F32(p.X); w.F32(p.Y);
                break;
            case InputControl.Cycle:
                w.U8(7);
                break;
            case InputControl.Hub h:
                w.U8(8); w.U8(h.Away);
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(c));
        }
        return w.ToArray();
    }

    public static InputControl DecodeControl(ReadOnlySpan<byte> data)
    {
        var r = new ByteReader(data);
        static InputControl.Reason ReadReason(ref ByteReader reader)
        {
            var raw = reader.U8();
            if (raw > (byte)InputControl.Reason.Timeout) throw new FramingException($"input reason {raw}");
            return (InputControl.Reason)raw;
        }
        switch (r.U8())
        {
            case 1:
            {
                var y = Unposition(r.F32());
                var why = ReadReason(ref r);
                return new InputControl.Enter(y, why, r.U8());
            }
            case 2:
            {
                var y = Unposition(r.F32());
                return new InputControl.Leave(y, ReadReason(ref r));
            }
            case 3: return new InputControl.Release();
            case 4: return new InputControl.Keepalive();
            case 5:
            {
                var mode = r.U8();
                // Older senders send no side; an unknown side means right
                var side = InputSide.Right;
                if (r.Remaining > 0)
                {
                    var raw = r.U8();
                    if (raw <= (byte)InputSide.Bottom) side = (InputSide)raw;
                }
                byte flags = r.Remaining > 0 ? r.U8() : (byte)0;
                return new InputControl.Mode(mode, side, flags);
            }
            case 6:
            {
                var x = r.F32();
                var y = r.F32();
                if (!float.IsFinite(x) || !float.IsFinite(y)) throw new FramingException("input position");
                return new InputControl.Position(Math.Min(Math.Max(x, 0), 1), Math.Min(Math.Max(y, 0), 1));
            }
            case 7: return new InputControl.Cycle();
            case 8: return new InputControl.Hub(r.U8());
            case var kind: throw new FramingException($"input control {kind}");
        }
    }
}
