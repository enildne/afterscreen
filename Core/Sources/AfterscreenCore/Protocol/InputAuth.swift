import CryptoKit
import Foundation

/// Authentication of input messages, so a stranger on the network cannot type on the receiver
/// Only HMAC-SHA256 and HKDF-SHA256 are needed; every byte below is fixed so other platforms match it
///
/// Secret `S` (32 bytes), as for a handover, known to both ends and never sent:
///   with a pairing key:  HMAC-SHA256(key: pairing key, "afterscreen handover" ‖ handoverToken)
///   without one (cable): SHA-256("afterscreen handover" ‖ handoverToken)
///   handoverToken: the 16 bytes from the welcome
///
/// The sender opens the cursor channel with `cursorChannel` carrying
///   u32 channelToken, u8[16] senderNonce, u8[32] proof          (little-endian; nonce and proof may be left out together)
///   proof = HMAC-SHA256(key: S, "afterscreen cursor-channel" ‖ u32 channelToken ‖ senderNonce)
/// A fresh random senderNonce per channel; the receiver refuses one it has seen in this session
/// Without a valid proof the channel works for cursor and sound only: input on it is dropped
///
/// Channel key `K` = HKDF-SHA256(ikm: S, salt: senderNonce, info: "afterscreen input v1", 32 bytes)
///
/// Every inputEvent (0x2A), inputControl (0x2B) and clipboard (0x2E) on that channel ends with
///   u32 seq, u8[16] tag
///   tag = first 16 bytes of HMAC-SHA256(key: K, u8 direction ‖ u8 messageType ‖ u32 seq ‖ payload)
///   direction: 0 sender → receiver, 1 receiver → sender; payload: the bytes before seq and tag
/// seq: each direction counts on its own, the first message is 1, each one is higher than the last
/// The receiver of a message drops one whose tag differs or whose seq is not higher than the last accepted;
/// the counters start again with a new channel (a new nonce, so a new K); a replay never verifies under another K
/// A sender whose seq would pass 2^32 - 1 opens a new channel
/// After a handover the sender opens a new channel: new nonce, seq from 1 again
public enum InputAuth {
    public static let tagLength = 16
    public static let nonceLength = 16
    public static let proofLength = 32
    public static let trailer = 4 + tagLength

    public enum Direction: UInt8 { case senderToReceiver = 0, receiverToSender = 1 }

    public static func channelProof(secret: SymmetricKey, token: UInt32, senderNonce: Data) -> Data {
        var h = HMAC<SHA256>(key: secret)
        h.update(data: Data("afterscreen cursor-channel".utf8))
        var w = ByteWriter(capacity: 4)
        w.u32(token)
        h.update(data: w.data)
        h.update(data: senderNonce)
        return Data(h.finalize())
    }

    public static func channelKey(secret: SymmetricKey, senderNonce: Data) -> SymmetricKey {
        // HKDF-SHA256 with one output block, from HMAC: CryptoKit's HKDF needs a newer macOS than the receiver targets
        var extract = HMAC<SHA256>(key: SymmetricKey(data: senderNonce))
        extract.update(data: secret.withUnsafeBytes { Data($0) })
        var expand = HMAC<SHA256>(key: SymmetricKey(data: Data(extract.finalize())))
        expand.update(data: Data("afterscreen input v1".utf8))
        expand.update(data: Data([1]))
        return SymmetricKey(data: Data(expand.finalize()))
    }

    static func tag(_ key: SymmetricKey, _ direction: Direction, _ type: MessageType, seq: UInt32, payload: Data) -> Data {
        var h = HMAC<SHA256>(key: key)
        var w = ByteWriter(capacity: 6)
        w.u8(direction.rawValue)
        w.u8(type.rawValue)
        w.u32(seq)
        h.update(data: w.data)
        h.update(data: payload)
        return Data(h.finalize().prefix(tagLength))
    }

    /// What one end of a channel sends: signs, counting up
    public struct Sealer {
        private let key: SymmetricKey
        private let direction: Direction
        private var seq: UInt32 = 0

        public init(key: SymmetricKey, direction: Direction) {
            self.key = key
            self.direction = direction
        }

        /// nil: the counter is spent; open a new channel
        public mutating func seal(_ type: MessageType, _ payload: Data) -> Data? {
            guard seq < UInt32.max else { return nil }
            seq += 1
            var w = ByteWriter(capacity: payload.count + trailer)
            w.bytes(payload)
            w.u32(seq)
            w.bytes(InputAuth.tag(key, direction, type, seq: seq, payload: payload))
            return w.data
        }
    }

    /// What one end of a channel receives: verifies, refusing old and altered messages
    public struct Opener {
        private let key: SymmetricKey
        private let direction: Direction
        private var last: UInt32 = 0

        /// `direction`: that of the messages to open
        public init(key: SymmetricKey, direction: Direction) {
            self.key = key
            self.direction = direction
        }

        /// The payload, or nil
        public mutating func open(_ type: MessageType, _ data: Data) -> Data? {
            guard data.count >= trailer else { return nil }
            let body = data.prefix(data.count - trailer)
            var r = ByteReader(data.suffix(trailer))
            guard let seq = try? r.u32(), let tag = try? r.bytes(tagLength), seq > last,
                  Pairing.matches(tag, InputAuth.tag(key, direction, type, seq: seq, payload: Data(body))) else { return nil }
            last = seq
            return Data(body)
        }
    }
}

/// cursorChannel: u32 session token from welcome, then optionally the proof (see `InputAuth`)
public struct ChannelHello: Equatable {
    public var token: UInt32
    public var senderNonce: Data?
    public var proof: Data?

    public init(token: UInt32, senderNonce: Data? = nil, proof: Data? = nil) {
        self.token = token
        self.senderNonce = senderNonce
        self.proof = proof
    }

    public func encode() -> Data {
        var w = ByteWriter(capacity: 4 + InputAuth.nonceLength + InputAuth.proofLength)
        w.u32(token)
        if let n = senderNonce, let p = proof, n.count == InputAuth.nonceLength, p.count == InputAuth.proofLength {
            w.bytes(n)
            w.bytes(p)
        }
        return w.data
    }

    public static func decode(_ data: Data) throws -> ChannelHello {
        var r = ByteReader(data)
        let token = try r.u32()
        guard data.count == 4 + InputAuth.nonceLength + InputAuth.proofLength else { return ChannelHello(token: token) }
        return ChannelHello(token: token, senderNonce: try r.bytes(InputAuth.nonceLength), proof: try r.bytes(InputAuth.proofLength))
    }
}
