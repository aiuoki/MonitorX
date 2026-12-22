import AppKit
import Observation

let base = ProcessInfo.processInfo.environment["MAC_PANEL_URL"] ?? "http://127.0.0.1:4711"

/// The system language until one is chosen in Settings. Observable, so open views redraw when it changes.
@Observable final class Language {
    static let shared = Language()
    static let system = Locale.preferredLanguages.first?.hasPrefix("es") == true ? "es" : "en"
    /// Only a language chosen here is passed on to the pages, which keep their own choice otherwise.
    private(set) var chosen: String? = UserDefaults.standard.string(forKey: "lang").flatMap { ["en", "es"].contains($0) ? $0 : nil }
    var code: String {
        get { chosen ?? Language.system }
        set { chosen = newValue; UserDefaults.standard.set(newValue, forKey: "lang") }
    }
    var locale: Locale {
        code == Language.system ? Locale(identifier: Locale.preferredLanguages.first ?? "en") : Locale(identifier: code == "es" ? "es_ES" : "en_GB")
    }
}
func tr(_ en: String, _ es: String) -> String { Language.shared.code == "es" ? es : en }

struct Now: Decodable {
    struct App: Decodable, Identifiable { let name: String; let memory: Double, cpu: Double; var id: String { name } }
    struct Memory: Decodable { let app: Double, wired: Double, compressed: Double, cached: Double, swapTotal: Double }
    struct Battery: Decodable { let percent: Double, charging: Bool, plugged: Bool }
    let memUsed: Double, memTotal: Double, pressure: String, swapUsed: Double, uptimeSec: Double, model: String
    let cpu: Double?, gpu: Double?, watts: Double?, rx: Double?, tx: Double?, io: Double?
    let diskTotal: Double?, diskFree: Double?, cpuTemp: Double?, gpuTemp: Double?, gpuMemory: Double?
    let cores: [Double]?, coresSystem: [Double]?, memory: Memory, battery: Battery?
    let top: [App], topCpu: [App]
    var memShare: Double { memUsed / max(memTotal, 1) }
    var diskShare: Double? { diskTotal.flatMap { t in diskFree.map { (t - $0) / max(t, 1) } } }
    var strained: Bool { pressure == "warning" || pressure == "critical" }
}

struct Usage: Decodable {
    struct Tokens: Decodable { let used: Double; let left: Double? }
    struct Row: Decodable { let key: String, source: String; let percent: Double; let resetsAt: Double?; let tokens: Tokens? }
    struct Day: Decodable, Identifiable { let day: String; let cost: Double, tokens: Double; var id: String { day } }
    struct Total: Decodable { let cost: Double, tokens: Double }
    /// What is missing to read the exact limits. `used`: this Mac already has conversations.
    struct Setup: Decodable { let need: String; let command: String?; let used: Bool }
    let rows: [Row], days: [Day], month: Total
    let readAt: Double?, stale: Bool, setup: Setup?
    func row(_ key: String) -> Row? { rows.first { $0.key == key } }
}

enum Section: String, CaseIterable { case monitor, claude, settings, look, bar, about }

/// The halves of the panel that are on. The agent keeps the choice and never turns both off.
struct Parts: Decodable, Equatable { var mac = true, claude = true }

@Observable final class Model {
    var now: Now?
    var connection: Connection?
    var extras = Extras()
    var usage: Usage?
    var usageFailed = false
    var running = true
    var parts = Parts() {
        didSet {
            if parts == oldValue { return }
            if !parts.mac, section == .monitor { section = .claude }
            if !parts.claude, section == .claude { section = .monitor }
            onGauge?()
        }
    }
    /// No icon in the menu bar.
    var hidden = Model.savedHidden { didSet { UserDefaults.standard.set(hidden, forKey: "hidden"); onGauge?() } }
    private var chosen = Model.savedFigures
    /// The figures in the menu bar, never none: those of a half that is off give way to one of the other.
    var figures: [Figure] {
        get {
            let on = Figure.allCases.filter { chosen.contains($0) && ($0.ofClaude ? parts.claude : parts.mac) }
            return on.isEmpty ? [parts.mac ? .memory : .fiveHour] : on
        }
        set { chosen = newValue; UserDefaults.standard.set(newValue.map(\.rawValue).joined(separator: ","), forKey: "figures"); onGauge?() }
    }
    func toggle(_ f: Figure) { figures = figures.contains(f) ? (figures.count > 1 ? figures.filter { $0 != f } : figures) : figures + [f] }

    // The first versions had one figure: an `icon`, and which `gauge` or `limit` it measured.
    private static var savedHidden: Bool {
        let d = UserDefaults.standard
        return d.object(forKey: "hidden") == nil ? d.string(forKey: "icon") == "hidden" : d.bool(forKey: "hidden")
    }
    private static var savedFigures: [Figure] {
        let d = UserDefaults.standard
        if let text = d.string(forKey: "figures") { return text.split(separator: ",").compactMap { Figure(rawValue: String($0)) } }
        return [Figure(rawValue: d.string(forKey: d.string(forKey: "icon") == "claude" ? "limit" : "gauge") ?? "") ?? (d.string(forKey: "icon") == "claude" ? .fiveHour : .memory)]
    }

    var cards = CardLayout(UserDefaults.standard.string(forKey: "cards") ?? CardLayout.standard.text) {
        didSet { UserDefaults.standard.set(cards.text, forKey: "cards") }
    }
    /// Seconds between readings with the panel open, and closed.
    var pace = Model.saved("pace", 2, 2...10) { didSet { UserDefaults.standard.set(pace, forKey: "pace"); onPace?() } }
    var barPace = Model.saved("barPace", 30, 15...60) { didSet { UserDefaults.standard.set(barPace, forKey: "barPace"); onPace?() } }
    private static func saved(_ key: String, _ usual: Int, _ valid: ClosedRange<Int>) -> Int {
        let v = UserDefaults.standard.integer(forKey: key)
        return valid.contains(v) ? v : usual
    }
    var ring: RingStyle = RingStyle(rawValue: UserDefaults.standard.string(forKey: "ring") ?? "") ?? .blocks12 {
        didSet { UserDefaults.standard.set(ring.rawValue, forKey: "ring"); onGauge?() }
    }
    var section: Section = UserDefaults.standard.string(forKey: "section") == Section.claude.rawValue ? .claude : .monitor {
        didSet {
            // Settings and its pages are not places to come back to.
            if section == .monitor || section == .claude {
                lastHome = section
                UserDefaults.standard.set(section.rawValue, forKey: "section")
            }
            onSection?()
        }
    }
    private var lastHome = UserDefaults.standard.string(forKey: "section") == Section.claude.rawValue ? Section.claude : .monitor
    /// Where leaving Settings goes: the half seen last, if it is on.
    var home: Section { !parts.mac ? .claude : !parts.claude ? .monitor : lastHome }
    var showsPercent: Bool = UserDefaults.standard.object(forKey: "percent") as? Bool ?? true {
        didSet { UserDefaults.standard.set(showsPercent, forKey: "percent"); onGauge?() }
    }
    @ObservationIgnored var onSection: (() -> Void)?
    @ObservationIgnored var onGauge: (() -> Void)?
    @ObservationIgnored var onPace: (() -> Void)?

    /// The numbers in the menu bar.
    var readings: [Reading] {
        figures.map { f in
            switch f {
            case .memory: Reading(figure: f, share: now?.memShare, alarm: now?.strained == true)
            case .cpu: Reading(figure: f, share: now?.cpu.map { $0 / 100 })
            case .gpu: Reading(figure: f, share: now?.gpu.map { $0 / 100 })
            case .disk: Reading(figure: f, share: now?.diskShare)
            case .network: Reading(figure: f, rates: [rate(now?.rx), rate(now?.tx)])
            case .fiveHour, .week:
                usage?.row(f.rawValue).map { Reading(figure: f, share: $0.percent / 100, alarm: $0.percent >= 90, estimated: $0.source != "live") } ?? Reading(figure: f)
            }
        }
    }
}

/// Talks to the agent, and starts the bundled one when none is running.
final class Agent {
    private struct Health: Decodable { let app: String, version: String, pid: Int32?, uid: UInt32? }
    /// The port is shared by everyone who is logged in to this Mac: the figures of another person are not shown.
    private var ofAnother = false
    private let session: URLSession = {
        let c = URLSessionConfiguration.ephemeral
        c.urlCache = nil
        c.timeoutIntervalForRequest = 10
        return URLSession(configuration: c)
    }()

    func get<T: Decodable>(_ path: String, _ type: T.Type, method: String = "GET", _ done: @escaping (T?) -> Void) {
        if ofAnother, path != "/api/health" { return DispatchQueue.main.async { done(nil) } }
        var request = URLRequest(url: URL(string: base + path)!)
        request.httpMethod = method
        session.dataTask(with: request) { data, _, _ in
            let value = data.flatMap { try? JSONDecoder().decode(T.self, from: $0) }
            DispatchQueue.main.async { done(value) }
        }.resume()
    }

    func ensure(_ ready: @escaping () -> Void) {
        get("/api/health", Health.self) { [weak self] h in
            self?.ofAnother = h?.uid.map { $0 != getuid() } ?? false
            if self?.ofAnother == true { return ready() }
            if h?.app == "mac-panel", h?.version == Updater.version || Agent.isForeign { return ready() }
            // After an update, the agent of the version before is still running.
            if let h, h.app == "mac-panel" { Agent.stop(h.pid) }
            self?.start(after: h == nil ? 0 : 1)
            self?.wait(24, ready)
        }
    }

    private func wait(_ tries: Int, _ ready: @escaping () -> Void) {
        get("/api/health", Health.self) { [weak self] h in
            if h?.version == Updater.version || tries == 0 { return ready() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { self?.wait(tries - 1, ready) }
        }
    }

    /// Told to use another agent, by a variable meant for development: it is left alone.
    private static let isForeign = ProcessInfo.processInfo.environment["MAC_PANEL_URL"] != nil

    /// Ends the running agent. Its databases take a stop at any moment.
    private static func stop(_ pid: Int32?) {
        if let pid, pid > 1 { kill(pid, SIGTERM); return }
        // Versions before 1.0 do not say their process.
        var all = [Int32](repeating: 0, count: 8192)
        let n = Int(proc_listallpids(&all, Int32(all.count * MemoryLayout<Int32>.size)))
        for p in all.prefix(max(n, 0)) where p > 1 {
            var path = [CChar](repeating: 0, count: 4096)
            if proc_pidpath(p, &path, UInt32(path.count)) > 0, String(cString: path).hasSuffix(".app/Contents/MacOS/mac-panel") { kill(p, SIGTERM) }
        }
    }

    /// Starts the agent through macOS when `scripts/launchd.sh` set it up: a second one would fight for the port.
    private static func launchd() -> Bool {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        p.arguments = ["kickstart", "gui/\(getuid())/local.mac-panel"]
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return false }
        p.waitUntilExit()
        return p.terminationStatus == 0
    }

    /// Waits for the port of an agent that is ending. When macOS starts the agent itself, a second one ends at once.
    private func start(after seconds: Double) {
        if seconds == 0 { return start() }
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in self?.start() }
    }

    /// The agent keeps measuring after this app quits.
    private func start() {
        if Agent.launchd() { return }
        guard let agent = Bundle.main.url(forAuxiliaryExecutable: "mac-panel") else { return }
        let logs = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)[0].appendingPathComponent("Logs/mac-panel.log")
        if !FileManager.default.fileExists(atPath: logs.path) { FileManager.default.createFile(atPath: logs.path, contents: nil) }
        let p = Process()
        p.executableURL = agent
        p.standardInput = FileHandle.nullDevice
        if let out = try? FileHandle(forWritingTo: logs) {
            out.seekToEndOfFile()
            p.standardOutput = out
            p.standardError = out
        }
        try? p.run()
    }
}

// MARK: Formats

func gb(_ bytes: Double, _ digits: Int = 1) -> String { String(format: "%.\(digits)f GB", locale: .current, bytes / 1_073_741_824) }
/// Disks are sold and shown by macOS in decimal units.
func diskGB(_ bytes: Double, unit: Bool = true) -> String { String(format: unit ? "%.0f GB" : "%.0f", locale: .current, bytes / 1e9) }
/// Decimal units, as macOS shows files and disks.
func size(_ bytes: Double) -> String {
    for (n, unit) in [(1e12, "TB"), (1e9, "GB"), (1e6, "MB")] where bytes >= n {
        return String(format: bytes / n < 100 && n > 1e6 ? "%.1f " : "%.0f ", locale: .current, bytes / n) + unit
    }
    return String(format: "%.0f KB", locale: .current, bytes / 1e3)
}
func pct(_ v: Double?) -> String { v.map { "\(Int($0.rounded()))%" } ?? "–" }
func rate(_ v: Double?) -> String {
    guard let v else { return "–" }
    if v >= 1e6 { return String(format: "%.1f MB/s", locale: .current, v / 1e6) }
    return String(format: "%.0f KB/s", locale: .current, v / 1e3)
}
func money(_ v: Double) -> String { "$" + v.formatted(.number.precision(.fractionLength(v < 100 ? 2 : 0))) }
func compact(_ v: Double) -> String {
    for (n, s) in [(1e9, "B"), (1e6, "M"), (1e3, "K")] where v >= n {
        return String(format: v / n < 10 ? "%.1f" : "%.0f", locale: .current, v / n) + s
    }
    return "\(Int(v))"
}
func date(_ ms: Double, _ template: String) -> String {
    let f = DateFormatter()
    f.locale = Language.shared.locale
    f.setLocalizedDateFormatFromTemplate(template)
    return f.string(from: Date(timeIntervalSince1970: ms / 1000))
}
func ago(_ ms: Double) -> String {
    let min = Int((Date().timeIntervalSince1970 - ms / 1000) / 60)
    if min < 1 { return tr("just now", "ahora mismo") }
    return min < 60 ? tr("\(min) min ago", "hace \(min) min") : tr("\(min / 60) h ago", "hace \(min / 60) h")
}
