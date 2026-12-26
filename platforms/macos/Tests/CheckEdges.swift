// swiftc platforms/macos/Sources/TunaKvmMacBridge/EdgeTracker.swift platforms/macos/Tests/CheckEdges.swift -o /tmp/check-edges
import Foundation
import CoreGraphics

@main
struct CheckEdges {
    static func main() {
        let mac = CGRect(x: 0, y: 0, width: 1470, height: 956)
        let cases: [(String, CGPoint, CGPoint)] = [
            ("top", CGPoint(x: 735, y: 0), CGPoint(x: 0, y: -1)),
            ("left", CGPoint(x: 0, y: 420), CGPoint(x: -1, y: 0)),
            ("right", CGPoint(x: 1469, y: 420), CGPoint(x: 1, y: 0)),
            ("bottom", CGPoint(x: 735, y: 955), CGPoint(x: 0, y: 1)),
            ("top", .zero, CGPoint(x: -1, y: -6))
        ]
        for (side, point, delta) in cases {
            for returning in [true, false] {
                var t = EdgeTracker()
                t.screens = [mac]
                let edges = ["left","right","top","bottom"]
                precondition(t.sample(point, delta: delta, returning: returning, edges: edges, now: 1) == nil)
                precondition(t.sample(point, delta: nil, returning: nil, edges: edges, now: 1.1) == nil)
                let event = t.sample(point, delta: nil, returning: nil, edges: edges, now: 1.16)
                precondition(event?["side"] as? String == side && event?["returning"] as? Bool == returning)
                precondition(t.sample(point, delta: nil, returning: nil, edges: edges, now: 2.1) == nil)
            }
        }
        var t = EdgeTracker()
        t.screens = [mac, CGRect(x: -200, y: -800, width: 900, height: 800)]
        func sample(_ x: Int, _ time: Double) -> String? {
            t.sample(CGPoint(x: x,y: 0), delta: CGPoint(x: 0,y: -1), returning: false,
                     edges: ["top"], now: time)?["side"] as? String
        }
        precondition(sample(400, 1) == nil && sample(400, 2) == nil && !t.waiting)
        t.dwell = 0.3
        precondition(sample(735, 3) == nil && sample(735, 3.2) == nil && sample(735, 3.31) == "top")
        precondition(sample(735, 4) == nil)
        t.cancel()
        precondition(sample(735, 5) == nil)
        for (side, point, _) in cases.prefix(4) {
            var tracker = EdgeTracker()
            tracker.screens = [mac]
            let d = CGPoint(x: side == "left" ? -100 : side == "right" ? 100 : 0,
                            y: side == "top" ? -100 : side == "bottom" ? 100 : 0)
            let overshoot = CGPoint(x: point.x + d.x, y: point.y + d.y)
            let clipped = tracker.constrained(overshoot)
            precondition(clipped == point)
            precondition(tracker.sample(clipped, delta: d, returning: true, edges: [side], now: 1) == nil)
            let result = tracker.sample(clipped, delta: nil, returning: nil, edges: [side], now: 1.08)
            precondition(result?["returning"] as? Bool == true && result?["side"] as? String == side)
        }
        print("All edge checks passed")
    }
}
