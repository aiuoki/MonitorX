// What the app reads by itself, only while the monitor is on screen: battery, Bluetooth, other disks and network interfaces.
import Foundation
import IOKit
import SystemConfiguration

struct BatteryDetail: Equatable {
    var health: Double?, cycles: Int?, celsius: Double?, volts: Double?, amps: Double?, minutesLeft: Int?

    static func read() -> BatteryDetail? {
        let service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSmartBattery"))
        guard service != 0 else { return nil }
        defer { IOObjectRelease(service) }
        func property(_ entry: io_registry_entry_t, _ key: String) -> Any? { IORegistryEntryCreateCFProperty(entry, key as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() }
        // Each version of macOS keeps some of the figures in a different place: the battery, its data or its pack.
        var pack: io_registry_entry_t = 0
        IORegistryEntryGetChildEntry(service, kIOServicePlane, &pack)
        defer { if pack != 0 { IOObjectRelease(pack) } }
        let inner = [service, pack].filter { $0 != 0 }.compactMap { property($0, "BatteryData") as? [String: Any] }
        func number(_ key: String) -> Double? {
            ((property(service, key) as? NSNumber) ?? inner.lazy.compactMap { $0[key] as? NSNumber }.first).map { Double($0.int64Value) }
        }
        let left = number("TimeRemaining").map { Int($0) }
        let health = number("NominalChargeCapacity").flatMap { now in number("DesignCapacity").map { min(now / max($0, 1) * 100, 100) } }
        return BatteryDetail(health: health, cycles: number("CycleCount").map { Int($0) }, celsius: number("Temperature").map { $0 / 100 },
                             volts: number("Voltage").map { $0 / 1000 }, amps: number("Amperage").map { $0 / 1000 },
                             minutesLeft: left.flatMap { (1..<65535).contains($0) ? $0 : nil })
    }
}

struct BluetoothDevice: Equatable, Identifiable {
    enum Part { case main, left, right, box }
    struct Level: Equatable { let part: Part, percent: Int }
    let name: String, kind: String, levels: [Level]
    var id: String { name }
    var icon: String {
        switch kind {
        case "Headphones", "Headset": "headphones"
        case "Keyboard": "keyboard"
        case "Mouse": "computermouse"
        case "Trackpad": "rectangle.and.hand.point.up.left"
        case "Gamepad", "Game Controller": "gamecontroller"
        case "Speaker": "hifispeaker"
        default: "dot.radiowaves.left.and.right"
        }
    }

    /// The connected devices in a report of `system_profiler SPBluetoothDataType -json`.
    static func parse(_ report: Data) -> [BluetoothDevice] {
        let root = try? JSONSerialization.jsonObject(with: report) as? [String: Any]
        let adapters = root?["SPBluetoothDataType"] as? [[String: Any]] ?? []
        let connected = adapters.flatMap { $0["device_connected"] as? [[String: [String: Any]]] ?? [] }.flatMap { $0 }
        let keys: [(String, Part)] = [("Main", .main), ("Left", .left), ("Right", .right), ("Case", .box)]
        return connected.map { name, info in
            let levels = keys.compactMap { key, part in
                (info["device_batteryLevel\(key)"] as? String).flatMap { Int($0.trimmingCharacters(in: CharacterSet(charactersIn: "% "))) }.map { Level(part: part, percent: $0) }
            }
            return BluetoothDevice(name: name, kind: info["device_minorType"] as? String ?? "", levels: levels)
        }.sorted { $0.name < $1.name }
    }

    static func read() -> [BluetoothDevice] {
        let p = Process(), out = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/sbin/system_profiler")
        p.arguments = ["SPBluetoothDataType", "-json"]
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return [] }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return parse(data)
    }
}

/// A disk other than the one macOS runs from. Installers, which are read-only, and network folders are left out.
struct Volume: Equatable, Identifiable {
    let name: String, path: String, total: Double, free: Double
    var id: String { path }

    static func read() -> [Volume] {
        let keys: Set<URLResourceKey> = [.volumeLocalizedNameKey, .volumeIsLocalKey, .volumeIsReadOnlyKey, .volumeIsRootFileSystemKey, .volumeTotalCapacityKey, .volumeAvailableCapacityKey]
        let all = FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys: Array(keys), options: .skipHiddenVolumes) ?? []
        return all.compactMap { url in
            guard let v = try? url.resourceValues(forKeys: keys), v.volumeIsRootFileSystem != true, v.volumeIsLocal == true, v.volumeIsReadOnly != true,
                  let total = v.volumeTotalCapacity, total > 0, let free = v.volumeAvailableCapacity else { return nil }
            return Volume(name: v.volumeLocalizedName ?? url.lastPathComponent, path: url.path, total: Double(total), free: Double(free))
        }
    }
}

/// The addresses behind the connection in use, and the other interfaces that have one.
struct NetworkDetail: Equatable {
    struct Other: Equatable, Identifiable { let id: String, address: String }
    var interface: String, mask: String?, router: String?, dns: [String], others: [Other]

    static func read() -> NetworkDetail? {
        let pattern = "State:/Network/Interface/.*/IPv4"
        let keys = ["State:/Network/Global/IPv4", "State:/Network/Global/DNS"]
        guard let all = SCDynamicStoreCopyMultiple(nil, keys as CFArray, [pattern] as CFArray) as? [String: [String: Any]],
              let main = all[keys[0]], let name = main["PrimaryInterface"] as? String else { return nil }
        let others = all.compactMap { key, value -> Other? in
            let parts = key.split(separator: "/")
            guard parts.count == 5, parts[3] != name, parts[3] != "lo0", let ip = (value["Addresses"] as? [String])?.first else { return nil }
            return Other(id: String(parts[3]), address: ip)
        }
        let own = all["State:/Network/Interface/\(name)/IPv4"]
        return NetworkDetail(interface: name, mask: (own?["SubnetMasks"] as? [String])?.first, router: main["Router"] as? String,
                             dns: all[keys[1]]?["ServerAddresses"] as? [String] ?? [], others: others.sorted { $0.id < $1.id })
    }
}

struct Traffic: Decodable {
    struct Total: Decodable { let rx: Double, tx: Double }
    let today: Total, month: Total
}

/// Everything above, as last read.
struct Extras {
    var battery: BatteryDetail?, bluetooth: [BluetoothDevice] = [], volumes: [Volume] = [], network: NetworkDetail?, traffic: Traffic?
}

/// Reads each thing at its own pace, away from the main thread: a disk that is asleep can take seconds to answer.
final class Devices {
    private let queue = DispatchQueue(label: "devices", qos: .utility)
    private var due: [String: Date] = [:]

    /// The next `read` starts from scratch.
    func forget() { due = [:] }

    func read(_ cards: [CardKind], _ agent: Agent, into model: Model) {
        func every(_ seconds: Double, _ card: CardKind, _ work: () -> Void) {
            guard cards.contains(card), Date() >= due[card.rawValue] ?? .distantPast else { return }
            due[card.rawValue] = Date(timeIntervalSinceNow: seconds - 0.5)
            work()
        }
        func load<T: Equatable>(_ key: WritableKeyPath<Extras, T>, _ read: @escaping () -> T) {
            queue.async {
                let value = read()
                DispatchQueue.main.async { if model.extras[keyPath: key] != value { model.extras[keyPath: key] = value } }
            }
        }
        every(10, .battery) { load(\.battery, BatteryDetail.read) }
        every(10, .volumes) { load(\.volumes, Volume.read) }
        every(10, .netDetail) { load(\.network, NetworkDetail.read) }
        every(30, .bluetooth) { load(\.bluetooth, BluetoothDevice.read) }
        every(30, .traffic) { agent.get("/api/mac/traffic", Traffic.self) { if let t = $0 { model.extras.traffic = t } } }
    }
}
