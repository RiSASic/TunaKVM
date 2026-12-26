import Foundation
import CoreGraphics

/// All coordinates are Quartz desktop points. A seam between two displays is
/// traversable locally, even if it lies on the boundary of one display.
struct EdgeTracker {
    private struct Candidate {
        let side: String
        let returning: Bool
        let started: TimeInterval
        var push: CGFloat
    }
    private var pending: Candidate?
    private var last = -Double.infinity
    var dwell: TimeInterval = 0.15
    var screens: [CGRect] = [] {
        didSet {
            bounds = screens.reduce(CGRect.null) { $0.union($1) }
            cancel()
        }
    }
    private var bounds = CGRect.null
    mutating func cancel() { pending = nil }
    var waiting: Bool { pending != nil }

    /// Quartz can deliver a synthetic mouse event before WindowServer clips
    /// its position. Project onto a real monitor, never onto a desktop gap.
    func constrained(_ target: CGPoint) -> CGPoint {
        if screens.contains(where: { $0.contains(target) }) { return target }
        var closest = target
        var distance = CGFloat.infinity
        for screen in screens where !screen.isEmpty {
            let x = min(max(target.x, screen.minX), screen.maxX - 1)
            let y = min(max(target.y, screen.minY), screen.maxY - 1)
            let dx = target.x - x, dy = target.y - y
            let d = dx * dx + dy * dy
            if d < distance {
                distance = d
                closest = CGPoint(x: x, y: y)
            }
        }
        return closest
    }

    // A nil delta is a timer sample. It may complete a dwell, never start one.
    mutating func sample(_ point: CGPoint, delta: CGPoint?, returning: Bool?,
                         edges: [String], now: TimeInterval) -> [String: Any]? {
        guard let screen = screens.first(where: { $0.contains(point) }) else {
            cancel()
            return nil
        }
        let d = delta ?? .zero
        let options: [(String, CGFloat, CGFloat, CGPoint)] = [
            ("left", point.x - screen.minX, -d.x, CGPoint(x: screen.minX-1, y: point.y)),
            ("right", screen.maxX-1 - point.x, d.x, CGPoint(x: screen.maxX, y: point.y)),
            ("top", point.y - screen.minY, -d.y, CGPoint(x: point.x, y: screen.minY-1)),
            ("bottom", screen.maxY-1 - point.y, d.y, CGPoint(x: point.x, y: screen.maxY))
        ]
        let choices = options.filter { side, distance, _, outside in
            distance <= 1.5 && edges.contains(side) && !screens.contains { $0.contains(outside) }
        }
        let chosen = delta == nil ? choices.first { $0.0 == pending?.side }
                                  : choices.max { $0.2 < $1.2 }
        guard let (side, _, push, _) = chosen else { cancel(); return nil }
        if returning == true && push <= 0 && pending == nil { return nil }
        if let returning = returning, pending?.side != side || pending?.returning != returning {
            pending = Candidate(side: side, returning: returning, started: now, push: 0)
        }
        guard var c = pending else { return nil }
        c.push += max(0, push)
        pending = c
        let delay = c.push >= 18 ? min(0.06, dwell) : (c.returning ? 0.12 : dwell)
        guard now-c.started >= delay, now-last >= (c.returning ? 0.6 : 0.8) else { return nil }
        last = now
        cancel()
        let horizontal = side == "top" || side == "bottom"
        let offset = horizontal ? point.x - bounds.minX : point.y - bounds.minY
        let span = horizontal ? bounds.width : bounds.height
        return ["event": "edge", "side": side, "returning": c.returning,
                "fraction": min(1, max(0, offset / max(span-1, 1)))]
    }
}
