// The ring in the menu bar, in the styles offered in Settings. Every style is cut in pieces that
// fill clockwise from the top; the piece in progress is partly lit.
import AppKit

enum RingStyle: String, CaseIterable, Identifiable {
    case blocks12, blocks8, bars10, bars8
    var id: String { rawValue }
    var label: String {
        switch self {
        case .blocks12: tr("12 blocks", "12 bloques")
        case .blocks8: tr("8 blocks", "8 bloques")
        case .bars10: tr("10 bars", "10 rayitas")
        case .bars8: tr("8 bars", "8 rayitas")
        }
    }

    /// The pieces of a ring centred on `c`, in the order they fill.
    fileprivate func pieces(_ c: NSPoint) -> [NSBezierPath] {
        switch self {
        case .blocks12: blocks(12, gap: 1, c)
        case .blocks8: blocks(8, gap: 1.2, c)
        case .bars10: bars(10, from: 5.1, to: 7.6, width: 2.5, c)
        case .bars8: bars(8, from: 5, to: 7.4, width: 3.1, c)
        }
    }

    /// The angle, in degrees, of the middle of piece `i` of `n`.
    private func middle(_ i: Int, _ n: Int) -> Double { 90 - (Double(i) + 0.5) * 360 / Double(n) }

    /// A ring cut by gaps of the same width inside and outside.
    private func blocks(_ n: Int, gap: Double, _ c: NSPoint) -> [NSBezierPath] {
        let inner = 5.0, outer = 8.8, half = 180 / Double(n)
        let cut = { (radius: Double) in asin(gap / 2 / radius) * 180 / .pi }
        return (0..<n).map { i in
            let a = middle(i, n), p = NSBezierPath()
            p.appendArc(withCenter: c, radius: outer, startAngle: a - half + cut(outer), endAngle: a + half - cut(outer))
            p.appendArc(withCenter: c, radius: inner, startAngle: a + half - cut(inner), endAngle: a - half + cut(inner), clockwise: true)
            p.close()
            return p
        }
    }

    private func bars(_ n: Int, from: Double, to: Double, width: Double, _ c: NSPoint) -> [NSBezierPath] {
        (0..<n).map { i in
            let a = middle(i, n) * .pi / 180, line = CGMutablePath()
            line.move(to: CGPoint(x: c.x + cos(a) * from, y: c.y + sin(a) * from))
            line.addLine(to: CGPoint(x: c.x + cos(a) * to, y: c.y + sin(a) * to))
            return NSBezierPath(cgPath: line.copy(strokingWithWidth: width, lineCap: .round, lineJoin: .round, miterLimit: 1))
        }
    }
}

/// A template image, so it follows the menu bar's color, unless it is an alarm.
func ringImage(_ share: Double?, alarm: Bool = false, style: RingStyle) -> NSImage {
    let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { r in
        let color = alarm ? NSColor.systemOrange : .black
        drawRing(share, color, style, NSPoint(x: r.midX, y: r.midY))
        return true
    }
    image.isTemplate = !alarm
    return image
}

func drawRing(_ share: Double?, _ color: NSColor, _ style: RingStyle, _ center: NSPoint) {
    let pieces = style.pieces(center)
    for (i, piece) in pieces.enumerated() {
        let lit = min(max((share ?? 0) * Double(pieces.count) - Double(i), 0), 1)
        color.withAlphaComponent(0.3 + 0.7 * lit).setFill()
        piece.fill()
    }
}
