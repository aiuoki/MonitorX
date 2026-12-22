// Draws the installer window's background: swift scripts/dmg-background.swift <file.tiff> <text>
import AppKit

func draw(_ scale: Int) -> NSBitmapImageRep {
    let w = 640, h = 700 // taller than the window, which grows when Finder shows its bars
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: w * scale, pixelsHigh: h * scale, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: w, height: h)
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGradient(starting: NSColor(white: 0.99, alpha: 1), ending: NSColor(white: 0.90, alpha: 1))!.draw(in: NSRect(x: 0, y: 0, width: w, height: h), angle: -90)
    func text(_ s: String, _ y: Double, _ size: Double, _ weight: NSFont.Weight, _ gray: Double) {
        let a = NSAttributedString(string: s, attributes: [.font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: NSColor(white: gray, alpha: 1)])
        a.draw(at: NSPoint(x: (Double(w) - a.size().width) / 2, y: y))
    }
    text(CommandLine.arguments[2], 632, 20, .semibold, 0.12)
    let mid = 530.0
    // Between the icons, whose centres are at y = 170 from the top.
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 278, y: mid)); arrow.line(to: NSPoint(x: 360, y: mid))
    arrow.move(to: NSPoint(x: 338, y: mid + 22)); arrow.line(to: NSPoint(x: 361, y: mid)); arrow.line(to: NSPoint(x: 338, y: mid - 22))
    arrow.lineWidth = 8
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    NSColor(srgbRed: 0.16, green: 0.72, blue: 0.38, alpha: 1).setStroke()
    arrow.stroke()
    return rep
}
let data = NSBitmapImageRep.representationOfImageReps(in: [draw(1), draw(2)], using: .tiff, properties: [:])!
try! data.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
