// Development aid: `MonitorX --snapshot <folder>` saves a picture of each section and of the icon.
import AppKit
import SwiftUI

func snapshot(to folder: String) {
    let model = Model()
    func load<T: Decodable>(_ path: String, _ type: T.Type) -> T? {
        (try? Data(contentsOf: URL(string: base + path)!)).flatMap { try? JSONDecoder().decode(T.self, from: $0) }
    }
    model.parts = load("/api/settings", Parts.self) ?? Parts()
    model.now = load("/api/mac/now", Now.self)
    model.usage = load("/api/claude/usage", Usage.self)
    // Invented devices and addresses reserved for examples, so that the pictures can be shared.
    model.connection = Connection(interface: "en0", kind: .wifi, privateIP: "192.168.100.123", publicIP: "203.0.113.123")
    model.extras = Extras(battery: BatteryDetail(health: 97, cycles: 64, celsius: 31.2, volts: 12.4, amps: -1.1, minutesLeft: 412), bluetooth: [
        BluetoothDevice(name: "AirPods Pro", kind: "Headphones", levels: [.init(part: .left, percent: 100), .init(part: .right, percent: 98), .init(part: .box, percent: 12)]),
        BluetoothDevice(name: "Magic Keyboard", kind: "Keyboard", levels: [.init(part: .main, percent: 64)]),
    ], volumes: [Volume(name: "Backup", path: "/Volumes/Backup", total: 2e12, free: 0.8e12)],
    network: NetworkDetail(interface: "en0", mask: "255.255.255.0", router: "192.168.100.1", dns: ["192.168.100.1"], others: [.init(id: "utun4", address: "10.0.0.2")]),
    traffic: load("/api/mac/traffic", Traffic.self))
    let saved = model.section
    for dark in [true, false] {
        for s in Section.allCases where s == .monitor ? model.parts.mac : s == .claude ? model.parts.claude : true {
            model.section = s
            let view = PanelView(model: model, open: { _ in }, start: {}, turn: { _, _ in }, quit: {}).background(Color(light: 0xf2f2f2, dark: 0x262626))
            let host = NSHostingView(rootView: view)
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: host.fittingSize), styleMask: .borderless, backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.8))
            host.layoutSubtreeIfNeeded()
            save(host, "\(folder)/\(s.rawValue)-\(dark ? "dark" : "light").png")
        }
    }
    model.section = saved
    let icons = NSStackView(views: [0.0, 0.25, 0.6, 0.85].map { NSImageView(image: ringImage($0, alarm: $0 > 0.8, style: model.ring)) })
    icons.frame = NSRect(x: 0, y: 0, width: 100, height: 24)
    save(icons, folder + "/icon.png")
    let several = NSImageView(image: barImage(model.readings, percent: model.showsPercent, style: model.ring))
    several.frame = NSRect(origin: .zero, size: several.fittingSize)
    save(several, folder + "/bar.png")
}

private func save(_ view: NSView, _ path: String) {
    guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
    view.cacheDisplay(in: view.bounds, to: rep)
    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
}
