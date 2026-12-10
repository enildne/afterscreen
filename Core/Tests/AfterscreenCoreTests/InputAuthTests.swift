import CryptoKit
import XCTest
@testable import AfterscreenCore

/// The vectors were computed apart from this code (Python hmac/hashlib); other platforms check theirs against them
final class InputAuthTests: XCTestCase {
    private let secret = SymmetricKey(data: Data(0..<32))
    private let nonce = Data(0xA0..<0xB0)
    private func hex(_ d: Data) -> String { d.map { String(format: "%02x", $0) }.joined() }

    func testFixedVectors() {
        XCTAssertEqual(hex(InputAuth.channelProof(secret: secret, token: 0x01020304, senderNonce: nonce)),
                       "9a4d5390bd4b45e32a7a69385f5235f01f6d888032b6c3829c63a88261fb50f2")
        let key = InputAuth.channelKey(secret: secret, senderNonce: nonce)
        XCTAssertEqual(hex(key.withUnsafeBytes { Data($0) }), "b12442b99aa1e4d25654f39ee85d41a8b0d4440403487ae417eac0c623732006")
        var sealer = InputAuth.Sealer(key: key, direction: .senderToReceiver)
        let move = InputWire.encode(InputEvent.move(dx: 1, dy: -2))
        XCTAssertEqual(hex(sealer.seal(.inputEvent, move)!), hex(move) + "01000000" + "120c92fa205401d314e1ce097aefe782")
        // Receiver to sender: its own counter, here at 7
        var back = InputAuth.Sealer(key: key, direction: .receiverToSender)
        var last: Data?
        for _ in 0..<7 { last = back.seal(.inputControl, InputWire.encode(InputControl.keepalive)) }
        XCTAssertEqual(hex(last!), "04" + "07000000" + "eeb97ab5f3f350ccf0d94e6dc6debca0")
    }

    private func pair() -> (InputAuth.Sealer, InputAuth.Opener) {
        let key = InputAuth.channelKey(secret: secret, senderNonce: nonce)
        return (InputAuth.Sealer(key: key, direction: .senderToReceiver), InputAuth.Opener(key: key, direction: .senderToReceiver))
    }

    func testOpensWhatWasSealed() {
        var (s, o) = pair()
        let p = InputWire.encode(InputEvent.key(usage: 4, down: true, modifiers: 0, autorepeat: false))
        XCTAssertEqual(o.open(.inputEvent, s.seal(.inputEvent, p)!), p)
        XCTAssertEqual(o.open(.inputEvent, s.seal(.inputEvent, p)!), p)
    }

    func testRefusesReplayOldOrderAlteredAndWrongKind() {
        var (s, o) = pair()
        let p = InputWire.encode(InputEvent.move(dx: 1, dy: 1))
        let a = s.seal(.inputEvent, p)!, b = s.seal(.inputEvent, p)!, c = s.seal(.inputEvent, p)!
        XCTAssertNotNil(o.open(.inputEvent, b))
        XCTAssertNil(o.open(.inputEvent, b), "replay")
        XCTAssertNil(o.open(.inputEvent, a), "older than the last")
        XCTAssertNotNil(o.open(.inputEvent, c), "a gap is fine: only higher counts")
        var d = s.seal(.inputEvent, p)!
        d[0] ^= 1
        XCTAssertNil(o.open(.inputEvent, d), "payload altered")
        var e = s.seal(.inputEvent, p)!
        e[e.count - 1] ^= 1
        XCTAssertNil(o.open(.inputEvent, e), "tag altered")
        XCTAssertNil(o.open(.inputControl, s.seal(.inputEvent, p)!), "the message type is bound")
        XCTAssertNil(o.open(.inputEvent, Data([1, 2, 3])), "too short")
    }

    func testDirectionAndKeyAreBound() {
        let key = InputAuth.channelKey(secret: secret, senderNonce: nonce)
        var s = InputAuth.Sealer(key: key, direction: .senderToReceiver)
        var reflected = InputAuth.Opener(key: key, direction: .receiverToSender)
        XCTAssertNil(reflected.open(.inputEvent, s.seal(.inputEvent, Data([1]))!), "a message cannot be sent back")
        var other = InputAuth.Opener(key: InputAuth.channelKey(secret: secret, senderNonce: Data(repeating: 0, count: 16)), direction: .senderToReceiver)
        XCTAssertNil(other.open(.inputEvent, s.seal(.inputEvent, Data([1]))!), "another channel's key")
        var wrongSecret = InputAuth.Opener(key: InputAuth.channelKey(secret: SymmetricKey(data: Data(1..<33)), senderNonce: nonce), direction: .senderToReceiver)
        XCTAssertNil(wrongSecret.open(.inputEvent, s.seal(.inputEvent, Data([1]))!))
    }

    func testReceiverToSenderInputEventOpens() {
        let key = InputAuth.channelKey(secret: secret, senderNonce: nonce)
        var sealer = InputAuth.Sealer(key: key, direction: .receiverToSender)
        var opener = InputAuth.Opener(key: key, direction: .receiverToSender)
        let payload = InputWire.encode(InputEvent.move(dx: 3, dy: -1))
        XCTAssertEqual(opener.open(.inputEvent, sealer.seal(.inputEvent, payload)!), payload)
        var classic = InputAuth.Opener(key: key, direction: .senderToReceiver)
        XCTAssertNil(classic.open(.inputEvent, sealer.seal(.inputEvent, payload)!), "wrong direction")
    }

    func testChannelHelloRoundTripAndPlainForm() throws {
        let proof = InputAuth.channelProof(secret: secret, token: 9, senderNonce: nonce)
        let full = ChannelHello(token: 9, senderNonce: nonce, proof: proof)
        XCTAssertEqual(try ChannelHello.decode(full.encode()), full)
        XCTAssertEqual(full.encode().count, 52)
        XCTAssertEqual(Array(ChannelHello(token: 9).encode()), [9, 0, 0, 0])
        XCTAssertEqual(try ChannelHello.decode(Data([9, 0, 0, 0])), ChannelHello(token: 9))
        XCTAssertEqual(try ChannelHello.decode(Data([9, 0, 0, 0, 1, 2])), ChannelHello(token: 9), "a partial proof counts as none")
    }

    func testCableSecretWithoutKeyDiffersFromKeyed() {
        let token = Data(repeating: 7, count: 16)
        XCTAssertNotEqual(Handover.secret(key: nil, token: token).withUnsafeBytes { Data($0) },
                          Handover.secret(key: Data(repeating: 1, count: 32), token: token).withUnsafeBytes { Data($0) })
    }
}
