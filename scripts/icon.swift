// Draws the artwork of the app icon: swift scripts/icon.swift > menubar/icon/AppIcon.icon/Assets/Gauge.svg
// Shapes are filled outlines, because actool closes stroked lines with a stray edge.
import CoreGraphics
import Foundation

let center = CGPoint(x: 512, y: 547) // a little low: the ring is open at the bottom
func point(_ degrees: Double, _ r: Double) -> CGPoint {
    let a = degrees * .pi / 180
    return CGPoint(x: center.x + r * sin(a), y: center.y - r * cos(a))
}
func svg(_ points: [CGPoint], _ color: String) -> String {
    let line = CGMutablePath()
    line.addLines(between: points)
    var d = ""
    let f = { (p: CGPoint) in String(format: "%.1f %.1f", p.x, p.y) }
    line.copy(strokingWithWidth: 64, lineCap: .round, lineJoin: .round, miterLimit: 10).applyWithBlock { e in
        let p = e.pointee.points
        switch e.pointee.type {
        case .moveToPoint: d += "M\(f(p[0]))"
        case .addLineToPoint: d += "L\(f(p[0]))"
        case .addQuadCurveToPoint: d += "Q\(f(p[0])) \(f(p[1]))"
        case .addCurveToPoint: d += "C\(f(p[0])) \(f(p[1])) \(f(p[2]))"
        case .closeSubpath: d += "Z"
        @unknown default: break
        }
    }
    return "  <path fill=\"\(color)\" d=\"\(d)\"/>"
}

print("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1024\" height=\"1024\" viewBox=\"0 0 1024 1024\">")
for i in 0..<10 {
    let a = -135 + Double(i) * 30
    print(svg([point(a, 310), point(a, 380)], i < 3 ? "#4A4E52" : "#3BE477"))
}
let pulse = [(-142, 18), (-87, 18), (-30, -107), (44, 133), (92, 18), (142, 18)]
print(svg(pulse.map { CGPoint(x: center.x + Double($0.0), y: center.y + Double($0.1)) }, "#FFFFFF"))
print("</svg>")
