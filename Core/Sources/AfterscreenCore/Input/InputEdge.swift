import CoreGraphics
import Foundation

/// The sender's screen edge input leaves by; `arrival` is the receiver's edge it comes in by, and leaves by to come back
/// Right and left meet across: the sender's right edge meets the receiver's left edge
/// Top and bottom keep to the same side: the receiver's screen is the streamed one, so down off the bottom
/// comes in at the bottom, and pushing down there goes back
public enum InputSide: UInt8, CaseIterable {
    case right = 0, left = 1, top = 2, bottom = 3

    /// The receiver's edge for input leaving by this one
    public var arrival: InputSide { runsVertically ? opposite : self }

    /// Right or left: itself when it is one, else right
    public var leftOrRight: InputSide { runsVertically ? self : .right }

    public var opposite: InputSide {
        switch self {
        case .right: return .left
        case .left: return .right
        case .top: return .bottom
        case .bottom: return .top
        }
    }

    public var title: String {
        switch self {
        case .right: return L10n.t("Right", "오른쪽")
        case .left: return L10n.t("Left", "왼쪽")
        case .top: return L10n.t("Top", "위")
        case .bottom: return L10n.t("Bottom", "아래")
        }
    }

    /// Right and left edges run down; top and bottom run across
    public var runsVertically: Bool { self == .right || self == .left }
}

/// The edge of the sender's own screens the pointer leaves by
/// Points, top left origin
public struct InputEdge: Equatable {
    public var side: InputSide
    /// x of a right or left edge, y of a top or bottom edge
    public var line: CGFloat
    /// Where the screen at that edge starts along it, and how long it is
    public var start: CGFloat
    public var length: CGFloat

    public init(side: InputSide, line: CGFloat, start: CGFloat, length: CGFloat) {
        self.side = side
        self.line = line
        self.start = start
        self.length = length
    }

    /// The edge on `side`: the streamed (virtual) display's own, when nothing lies beyond it on that side
    /// Else the edge of the physical screens; a virtual display beside or past it blocks that edge:
    /// then the edge of all the screens, the virtual one's included
    public static func at(_ side: InputSide, physical: [CGRect], virtual: [CGRect]) -> InputEdge? {
        func extreme(_ r: CGRect) -> CGFloat {
            switch side {
            case .right: return r.maxX
            case .left: return r.minX
            case .top: return r.minY
            case .bottom: return r.maxY
            }
        }
        func outermost(_ screens: [CGRect]) -> CGFloat? {
            let values = screens.map(extreme)
            return side == .right || side == .bottom ? values.max() : values.min()
        }
        func blocks(_ v: CGRect, _ o: CGFloat) -> Bool {
            switch side {
            case .right: return v.minX >= o - 1
            case .left: return v.maxX <= o + 1
            case .top: return v.maxY <= o + 1
            case .bottom: return v.minY >= o - 1
            }
        }
        func along(_ r: CGRect) -> (start: CGFloat, length: CGFloat) {
            side.runsVertically ? (r.minY, r.height) : (r.minX, r.width)
        }
        // Whether any other screen lies beyond `v` on `side`, over some of its length
        func hasNeighbour(_ v: CGRect, in all: [CGRect]) -> Bool {
            all.contains { r in
                guard r != v else { return false }
                let beyond: Bool
                switch side {
                case .right: beyond = r.minX >= v.maxX - 1
                case .left: beyond = r.maxX <= v.minX + 1
                case .top: beyond = r.maxY <= v.minY + 1
                case .bottom: beyond = r.minY >= v.maxY - 1
                }
                let overlap = side.runsVertically ? min(r.maxY, v.maxY) - max(r.minY, v.minY) : min(r.maxX, v.maxX) - max(r.minX, v.minX)
                return beyond && overlap > 0
            }
        }
        if let v = virtual.first(where: { !hasNeighbour($0, in: physical + virtual) }) {
            return InputEdge(side: side, line: extreme(v), start: along(v).start, length: along(v).length)
        }
        var screens = physical
        if let o = outermost(physical), virtual.contains(where: { blocks($0, o) }) { screens = physical + virtual }
        if screens.isEmpty { screens = virtual }
        // Screens stacked along the edge make one edge: from the first to the last
        guard let o = outermost(screens) else { return nil }
        let atEdge = screens.filter { extreme($0) == o }
        guard let first = atEdge.map({ along($0).start }).min(), let last = atEdge.map({ along($0).start + along($0).length }).max() else { return nil }
        return InputEdge(side: side, line: o, start: first, length: last - first)
    }

    /// How far inside the edge `p` is, points; negative past it
    public func depth(at p: CGPoint) -> CGFloat {
        switch side {
        case .right: return line - p.x
        case .left: return p.x - line
        case .top: return p.y - line
        case .bottom: return line - p.y
        }
    }

    private func across(_ p: CGPoint) -> CGFloat { side.runsVertically ? p.y : p.x }
    private func within(_ p: CGPoint) -> Bool { across(p) >= start && across(p) < start + length }

    /// A move outward at the edge, on the screen that holds it
    /// Any sideways part of the move, a diagonal's, does not matter
    public func isPushing(at p: CGPoint, dx: Float, dy: Float) -> Bool {
        guard within(p) else { return false }
        switch side {
        case .right: return dx > 0 && p.x >= line - 1.5
        case .left: return dx < 0 && p.x <= line + 1.5
        case .top: return dy < 0 && p.y <= line + 1.5
        case .bottom: return dy > 0 && p.y >= line - 1.5
        }
    }

    /// 0...1 along the edge: down for right and left, across for top and bottom
    public func fraction(at p: CGPoint) -> Float { Float(min(1, max(0, (across(p) - start) / max(1, length)))) }

    /// Just inside the edge, `fraction` of the way along it
    public func point(fraction: Float) -> CGPoint {
        let a = start + CGFloat(min(1, max(0, fraction))) * (length - 1)
        switch side {
        case .right: return CGPoint(x: line - 2, y: a)
        case .left: return CGPoint(x: line + 2, y: a)
        case .top: return CGPoint(x: a, y: line + 2)
        case .bottom: return CGPoint(x: a, y: line - 2)
        }
    }
}

/// The border between two of the sender's displays that sit side by side, for a receiver placed between them
/// Points, top left origin
public struct InputSeam: Equatable {
    /// Points of push against a border before the pointer goes over; a move back starts it again
    public static let resistance: CGFloat = 30
    /// The most one move adds, so that a single jerk of a shaken mouse does not go over
    public static let step: CGFloat = 12
    public var x: CGFloat
    /// Where both displays run along it, and how long
    public var start: CGFloat
    public var length: CGFloat

    public init(x: CGFloat, start: CGFloat, length: CGFloat) {
        self.x = x
        self.start = start
        self.length = length
    }

    /// The leftmost border two of `screens` share; nil when none sit side by side
    public static func find(_ screens: [CGRect]) -> InputSeam? {
        var found: InputSeam?
        for a in screens {
            for b in screens where abs(b.minX - a.maxX) < 1 {
                let top = max(a.minY, b.minY), bottom = min(a.maxY, b.maxY)
                guard bottom - top > 0, a.maxX < found?.x ?? .infinity else { continue }
                found = InputSeam(x: a.maxX, start: top, length: bottom - top)
            }
        }
        return found
    }

    /// The edge a move from `last` to `p` left its display by: `.right` going over to the right, `.left` to the left
    public func crossing(from last: CGPoint, to p: CGPoint) -> InputSide? {
        guard p.y >= start, p.y < start + length else { return nil }
        // By where the pointer is, not the move's delta: a shaken mouse's delta can point the other way
        if last.x < x, p.x >= x { return .right }
        if last.x >= x, p.x < x { return .left }
        return nil
    }

    public func fraction(at p: CGPoint) -> Float { Float(min(1, max(0, (p.y - start) / max(1, length - 1)))) }

    /// Just inside the display on `side` of the border, `fraction` of the way down it
    public func point(_ side: InputSide, fraction: Float) -> CGPoint {
        CGPoint(x: side == .left ? x - 2 : x + 1, y: start + CGFloat(min(1, max(0, fraction))) * (length - 1))
    }
}
