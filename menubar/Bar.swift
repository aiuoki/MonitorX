// What the menu bar shows: one figure or several, of the Mac and of the Claude limits.
import AppKit

enum Figure: String, CaseIterable, Identifiable {
    case memory, cpu, gpu, disk, network, fiveHour = "five_hour", week = "seven_day"
    static let mac: [Figure] = [.memory, .cpu, .gpu, .disk, .network], claude: [Figure] = [.fiveHour, .week]
    var id: String { rawValue }
    var ofClaude: Bool { Figure.claude.contains(self) }
    var label: String {
        switch self {
        case .memory: tr("Memory", "Memoria")
        case .cpu: "CPU"
        case .gpu: "GPU"
        case .disk: tr("Disk", "Disco")
        case .network: tr("Network", "Red")
        case .fiveHour: tr("Claude 5 hours", "Claude 5 horas")
        case .week: tr("Claude week", "Claude semana")
        }
    }
    /// Beside its ring when there are several.
    var short: String {
        switch self {
        case .memory: "MEM"
        case .cpu: "CPU"
        case .gpu: "GPU"
        case .disk: tr("DISK", "DISCO")
        case .network: tr("NET", "RED")
        case .fiveHour: "5 H"
        case .week: tr("WEEK", "SEM")
        }
    }
}

struct Reading: Equatable {
    var figure: Figure
    var share: Double?, alarm = false, estimated = false
    /// Down and up, for the network.
    var rates: [String]?
    var percent: String { share.map { (estimated ? "≈" : "") + "\(Int(($0 * 100).rounded()))%" } ?? "–" }
    var spoken: String { "\(figure.label) \(rates.map { "↓ \($0[0]) ↑ \($0[1])" } ?? percent)" }
}

/// Several figures in one picture: each ring with its name and percentage, the network as two lines.
func barImage(_ readings: [Reading], percent: Bool, style: RingStyle) -> NSImage {
    let alarm = readings.contains { $0.alarm }
    let height = 20.0, gap = 9.0
    func text(_ s: String, _ size: Double, _ weight: NSFont.Weight, _ color: NSColor) -> NSAttributedString {
        NSAttributedString(string: s, attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: size, weight: weight), .foregroundColor: color])
    }
    func width(_ r: Reading) -> Double {
        if r.rates != nil { return ceil(text("↓ 000,0 MB/s", 9, .medium, .black).size().width) }
        let name = text(r.figure.short, percent ? 7.5 : 9, .semibold, .black).size().width
        return 18 + 4 + ceil(max(name, percent ? text("100%", 10.5, .medium, .black).size().width : 0))
    }
    let widths = readings.map(width)
    let image = NSImage(size: NSSize(width: widths.reduce(0, +) + gap * Double(max(readings.count - 1, 0)), height: height), flipped: false) { _ in
        var x = 0.0
        for (r, w) in zip(readings, widths) {
            // A template takes the color of the menu bar; with an alarm in it, the others ask for that color.
            let color = r.alarm ? NSColor.systemOrange : alarm ? .labelColor : .black
            if let rates = r.rates {
                for (s, y) in [("↑ " + rates[1], 9.5), ("↓ " + rates[0], -0.5)] {
                    let line = text(s, 9, .medium, color)
                    line.draw(at: NSPoint(x: x, y: y))
                }
            } else {
                drawRing(r.share, color, style, NSPoint(x: x + 9, y: height / 2))
                let name = text(r.figure.short, percent ? 7.5 : 9, .semibold, color.withAlphaComponent(percent ? 0.75 : 1))
                name.draw(at: NSPoint(x: x + 22, y: percent ? 10.5 : (height - name.size().height) / 2))
                if percent { text(r.percent, 10.5, r.alarm ? .bold : .medium, color).draw(at: NSPoint(x: x + 22, y: -1)) }
            }
            x += w + gap
        }
        return true
    }
    image.cacheMode = .never
    image.isTemplate = !alarm
    return image
}
