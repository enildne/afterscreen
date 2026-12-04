using System.Security.Cryptography;
using System.Text;

namespace Afterscreen.Protocol;

/// <summary>
/// Authentication of input messages, so a stranger on the network cannot type on the receiver (Mac <c>InputAuth</c>).
/// Only HMAC-SHA256 and HKDF-SHA256; every byte is fixed so the platforms match.
///
/// Secret S (32 bytes), as for a handover (<see cref="Handover.Secret"/>), known to both ends and never sent.
/// The sender opens the cursor channel with <c>cursorChannel</c> carrying u32 channelToken, u8[16] senderNonce, u8[32] proof
///   proof = HMAC-SHA256(S, "afterscreen cursor-channel" || u32 channelToken || senderNonce); nonce and proof may be left out together.
/// Channel key K = HKDF-SHA256(ikm S, salt senderNonce, info "afterscreen input v1", 32 bytes).
/// Every InputEvent and InputControl on that channel ends with u32 seq, u8[16] tag
///   tag = first 16 bytes of HMAC-SHA256(K, u8 direction || u8 messageType || u32 seq || payload)
///   direction: 0 sender to receiver, 1 receiver to sender; payload: the bytes before seq.
/// Each direction counts on its own from 1; a message is accepted only with a right tag and a higher seq.
/// A sender whose seq would pass 2^32 - 1 opens a new channel; after a handover or resume, too (new nonce, so a new K).
/// </summary>
public static class InputAuth
{
    public const int TagLength = 16;
    public const int NonceLength = 16;
    public const int ProofLength = 32;
    public const int Trailer = 4 + TagLength;

    public enum Direction : byte
    {
        SenderToReceiver = 0,
        ReceiverToSender = 1,
    }

    private static readonly byte[] ChannelLabel = Encoding.UTF8.GetBytes("afterscreen cursor-channel");
    private static readonly byte[] KeyInfo = Encoding.UTF8.GetBytes("afterscreen input v1");

    public static byte[] ChannelProof(byte[] secret, uint token, byte[] senderNonce)
    {
        using var hmac = new HMACSHA256(secret);
        hmac.TransformBlock(ChannelLabel, 0, ChannelLabel.Length, null, 0);
        var t = new ByteWriter(4);
        t.U32(token);
        var tb = t.ToArray();
        hmac.TransformBlock(tb, 0, tb.Length, null, 0);
        hmac.TransformFinalBlock(senderNonce, 0, senderNonce.Length);
        return hmac.Hash!;
    }

    public static byte[] ChannelKey(byte[] secret, byte[] senderNonce) =>
        HKDF.DeriveKey(HashAlgorithmName.SHA256, secret, 32, senderNonce, KeyInfo);

    public static byte[] Tag(byte[] key, Direction direction, MessageType type, uint seq, ReadOnlySpan<byte> payload)
    {
        var head = new ByteWriter(6);
        head.U8((byte)direction);
        head.U8((byte)type);
        head.U32(seq);
        using var hmac = IncrementalHash.CreateHMAC(HashAlgorithmName.SHA256, key);
        hmac.AppendData(head.ToArray());
        hmac.AppendData(payload);
        var full = hmac.GetHashAndReset();
        return full.AsSpan(0, TagLength).ToArray();
    }

    /// <summary>What one end of a channel sends: signs, counting up.</summary>
    public sealed class Sealer
    {
        private readonly byte[] _key;
        private readonly Direction _direction;
        private uint _seq;

        public Sealer(byte[] key, Direction direction)
        {
            _key = key;
            _direction = direction;
        }

        /// <summary>The payload with seq and tag, or null when the counter is spent (open a new channel).</summary>
        public byte[]? Seal(MessageType type, byte[] payload)
        {
            if (_seq == uint.MaxValue) return null;
            _seq++;
            var w = new ByteWriter(payload.Length + Trailer);
            w.Bytes(payload);
            w.U32(_seq);
            w.Bytes(Tag(_key, _direction, type, _seq, payload));
            return w.ToArray();
        }
    }

    /// <summary>What one end of a channel receives: verifies, refusing old and altered messages.</summary>
    public sealed class Opener
    {
        private readonly byte[] _key;
        private readonly Direction _direction;
        private uint _last;

        /// <param name="direction">That of the messages to open.</param>
        public Opener(byte[] key, Direction direction)
        {
            _key = key;
            _direction = direction;
        }

        /// <summary>The payload, or null.</summary>
        public byte[]? Open(MessageType type, byte[] data)
        {
            if (data.Length < Trailer) return null;
            var body = data.AsSpan(0, data.Length - Trailer);
            var r = new ByteReader(data.AsSpan(data.Length - Trailer));
            var seq = r.U32();
            var tag = r.Bytes(TagLength);
            if (seq <= _last) return null;
            if (!CryptographicOperations.FixedTimeEquals(tag, Tag(_key, _direction, type, seq, body))) return null;
            _last = seq;
            return body.ToArray();
        }
    }
}
