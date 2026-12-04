import CoreGraphics
import Foundation

/// The sender's screen edge input leaves by; the receiver's opposite edge is where it arrives
/// Right: the sender's right edge meets the receiver's left edge; top meets bottom, and so on
public enum InputSide: UInt8, CaseIterable {
    case right = 0, left = 1, top = 2, bottom = 3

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

    /// The edge of the physical screens on `side`
    /// A virtual display beside or past it blocks that edge:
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
        var screens = physical
        if let o = outermost(physical), virtual.contains(where: { blocks($0, o) }) { screens = physical + virtual }
        if screens.isEmpty { screens = virtual }
        // Screens stacked along the edge make one edge: from the first to the last
        guard let o = outermost(screens) else { return nil }
        let atEdge = screens.filter { extreme($0) == o }
        guard let first = atEdge.map({ along($0).start }).min(), let last = atEdge.map({ along($0).start + along($0).length }).max() else { return nil }
        return InputEdge(side: side, line: o, start: first, length: last - first)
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
