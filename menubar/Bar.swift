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

private let barGap = 9.0

private func barText(_ s: String, _ size: Double, _ weight: NSFont.Weight, _ color: NSColor) -> NSAttributedString {
    NSAttributedString(string: s, attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: size, weight: weight), .foregroundColor: color])
}

/// With one figure of the Mac and one of Claude, their icons already tell them apart.
private func needNames(_ readings: [Reading]) -> Bool {
    Dictionary(grouping: readings) { $0.figure.ofClaude }.contains { $0.value.count > 1 }
}

private func barWidth(_ r: Reading, percent: Bool, named: Bool) -> Double {
    if r.rates != nil { return ceil(barText("↓ 000,0 MB/s", 9, .medium, .black).size().width) }
    if !named { return percent ? 18 + 4 + ceil(barText(r.percent, 12, r.alarm ? .bold : .regular, .black).size().width) : 18 }
    let name = barText(r.figure.short, percent ? 7.5 : 9, .semibold, .black).size().width
    return 18 + 4 + ceil(max(name, percent ? barText("100%", 10.5, .medium, .black).size().width : 0))
}

/// The figure drawn at `x` in the picture below. The space between two goes half to each.
func figure(at x: Double, _ readings: [Reading], percent: Bool) -> Figure? {
    var end = -barGap / 2
    let named = needNames(readings)
    for r in readings {
        end += barWidth(r, percent: percent, named: named) + barGap
        if x < end { return r.figure }
    }
    return readings.last?.figure
}

/// The figure of the menu bar button under a point of the screen, or nil outside the button.
@MainActor func figure(under point: NSPoint, _ button: NSStatusBarButton, _ readings: [Reading], percent: Bool) -> Figure? {
    guard let place = button.window?.convertToScreen(button.convert(button.bounds, to: nil)),
          place.insetBy(dx: -2, dy: -4).contains(point), let picture = button.image?.size.width else { return nil }
    return figure(at: point.x - place.midX + picture / 2, readings, percent: percent)
}

/// Several figures in one picture: each icon with its percentage, and its name if needed; the network as two lines.
func barImage(_ readings: [Reading], percent: Bool, style: RingStyle) -> NSImage {
    let alarm = readings.contains { $0.alarm }
    let height = 20.0, gap = barGap, text = barText
    let named = needNames(readings), widths = readings.map { barWidth($0, percent: percent, named: named) }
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
                let center = NSPoint(x: x + 9, y: height / 2)
                if r.figure.ofClaude { drawStar(r.share, color, center) } else { drawRing(r.share, color, style, center) }
                if named {
                    let name = text(r.figure.short, percent ? 7.5 : 9, .semibold, color.withAlphaComponent(percent ? 0.75 : 1))
                    name.draw(at: NSPoint(x: x + 22, y: percent ? 10.5 : (height - name.size().height) / 2))
                }
                if percent, !named {
                    let number = text(r.percent, 12, r.alarm ? .bold : .regular, color)
                    number.draw(at: NSPoint(x: x + 22, y: (height - number.size().height) / 2))
                } else if percent { text(r.percent, 10.5, r.alarm ? .bold : .medium, color).draw(at: NSPoint(x: x + 22, y: -1)) }
            }
            x += w + gap
        }
        return true
    }
    image.cacheMode = .never
    image.isTemplate = !alarm
    return image
}
