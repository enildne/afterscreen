import CoreGraphics
import Foundation

/// A sender played by a receiver's own keyboard and mouse: when its pointer goes back to the receiver
/// By the same border it would send its own input over: the seam between two displays, else the chosen edge
public struct InputReturnGate {
    public enum Result: Equatable {
        case play(dx: Float, dy: Float)
        /// Back to the receiver, by its `side` edge, `y` of the way along it
        case leave(side: InputSide, y: Float)
    }

    private var total: CGFloat = 0

    /// At a top or bottom edge input comes in where it leaves: not until the pointer has been away from it
    private var armed = true

    public init() {}

    /// Input arrives; `edge`: the one it may leave by, nil between two displays
    public mutating func enter(edge: InputEdge?) {
        total = 0
        armed = edge?.side.runsVertically ?? true
    }

    /// `p`: this Mac's pointer before the move. `held`: a button is down, so a drag stays here
    public mutating func move(dx: Float, dy: Float, at p: CGPoint, held: Bool, seam: InputSeam?, edge: InputEdge?) -> Result {
        let play = Result.play(dx: dx, dy: dy)
        guard !held else {
            total = 0
            return play
        }
        if let s = seam {
            let onLeft = p.x < s.x
            let next = p.x + CGFloat(dx)
            let toward = onLeft ? dx > 0 && next >= s.x - 2 : dx < 0 && next <= s.x + 1
            guard toward, p.y >= s.start, p.y < s.start + s.length else {
                if dx != 0 { total = 0 }
                return play
            }
            if push(CGFloat(abs(dx))) {
                // From the left display the pointer goes into the receiver's left edge
                return .leave(side: onLeft ? .left : .right, y: s.fraction(at: p))
            }
            // Held just short of the border until the push is enough
            return .play(dx: Float((onLeft ? s.x - 2 : s.x + 1) - p.x), dy: dy)
        }
        guard let g = edge else { return play }
        if !armed {
            armed = g.depth(at: p) > InputRouter.armDepth
            return play
        }
        guard g.isPushing(at: p, dx: dx, dy: dy) else {
            if g.side.runsVertically ? dx != 0 : dy != 0 { total = 0 }
            return play
        }
        if push(CGFloat(abs(g.side.runsVertically ? dx : dy))) { return .leave(side: g.side.arrival, y: g.fraction(at: p)) }
        return play
    }

    private mutating func push(_ along: CGFloat) -> Bool {
        total += min(InputSeam.step, along)
        guard total >= InputSeam.resistance else { return false }
        total = 0
        return true
    }
}
