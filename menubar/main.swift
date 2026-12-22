// MonitorX: a menu bar client of the local mac-panel agent. A ring shows one number of the Mac or of
// the Claude limits; clicking it opens a panel with the monitor, the Claude usage and the settings.
// With the ring hidden, opening the app shows the panel and closing the panel ends the app.
import AppKit
import SwiftUI

final class Panel: NSObject, NSApplicationDelegate {
    private var item: NSStatusItem?
    private let model = Model()
    private let agent = Agent()
    private let publicIP = PublicIP()
    private let devices = Devices()
    private var flyout: Flyout?
    private var timer: Timer?
    private var outsideClicks: Any?
    private var lastUsage = Date.distantPast
    private var readingUsage = false
    private struct Drawn: Equatable { let readings: [Reading], percent: Bool, ring: RingStyle, language: String }
    private var drawn: Drawn?

    func applicationDidFinishLaunching(_ note: Notification) {
        guard Welcome.isInstalled else {
            Welcome.askToInstall()
            return NSApp.terminate(nil)
        }
        model.onGauge = { [weak self] in
            self?.draw()
            self?.refresh()
        }
        model.onSection = { [weak self] in self?.refresh() }
        model.onPace = { [weak self] in self?.schedule() }
        draw()

        // Opened by hand: show the panel. Opened at login (or with --quiet): only the icon.
        let event = NSAppleEventManager.shared().currentAppleEvent
        let atLogin = event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
        let quiet = atLogin || CommandLine.arguments.contains("--quiet")
        agent.ensure { [weak self] in
            guard let self else { return }
            if !quiet {
                Welcome.askIfNew()
                return self.show()
            }
            // Started at login with the ring hidden: the agent is running, which is all there is to do.
            if self.model.hidden { return NSApp.terminate(nil) }
            self.refresh()
        }
        schedule()
    }

    /// Double-clicking the app while it runs opens the panel.
    func applicationShouldHandleReopen(_ app: NSApplication, hasVisibleWindows: Bool) -> Bool {
        agent.ensure { [weak self] in self?.show() }
        return false
    }

    /// Seldom for the icon; every few seconds while the panel is open.
    private func schedule() {
        timer?.invalidate()
        let t = Timer(timeInterval: Double(flyout == nil ? model.barPace : model.pace), repeats: true) { [weak self] _ in self?.refresh() }
        t.tolerance = flyout == nil ? Double(model.barPace) / 3 : 0.2
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    private func refresh() {
        Task { @MainActor in Updater.shared.checkDaily() }
        agent.get("/api/settings", Parts.self) { [weak self] parts in
            guard let self else { return }
            model.running = parts != nil
            if let parts { model.parts = parts }
            measure()
        }
    }

    private func measure() {
        let live = flyout != nil && [.monitor, .look].contains(model.section) && model.parts.mac
        if live {
            if model.cards.visible.contains(.network) { readConnection() }
            devices.read(model.cards.visible, agent, into: model)
        }
        if model.parts.mac, flyout != nil || model.figures.contains(where: { !$0.ofClaude }) {
            agent.get("/api/mac/now" + (live ? "?live=\(model.pace * 1000)" : ""), Now.self) { [weak self] n in
                self?.model.now = n
                self?.draw()
                // An agent that has just started has no sample yet; do not wait for the next round.
                if n == nil, self?.model.running == true {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 2) { if self?.model.now == nil { self?.refresh() } }
                }
            }
        }
        // For the ring alone, a little slower than the 5 minutes at which the agent asks Claude Code.
        let every: Double? = flyout != nil && (model.section == .claude || (model.section == .look && !model.parts.mac)) ? 30 : model.figures.contains(where: \.ofClaude) ? 330 : nil
        if model.parts.claude, let every, model.usage == nil || Date().timeIntervalSince(lastUsage) > every, !readingUsage {
            lastUsage = Date()
            readingUsage = true
            agent.get("/api/claude/usage", Usage.self) { [weak self] u in
                self?.readingUsage = false
                if let u { self?.model.usage = u }
                self?.model.usageFailed = u == nil
                self?.draw()
            }
        }
    }

    /// Only while the network card is on screen: the public address takes a request to the internet.
    private func readConnection() {
        let c = publicIP.fill(Connection.current()) { [weak self] in self?.readConnection() }
        if c != model.connection { model.connection = c }
    }

    private func turn(_ part: String, _ on: Bool) {
        agent.get("/api/settings?\(part)=\(on)", Parts.self, method: "POST") { [weak self] parts in
            if let parts { self?.model.parts = parts }
            self?.refresh()
        }
    }

    private func draw() {
        if model.hidden {
            if let item { NSStatusBar.system.removeStatusItem(item) }
            item = nil
            drawn = nil
            return
        }
        let button = (item ?? addItem()).button
        let look = Drawn(readings: model.readings.map { r in
            // A change too small to be seen is not worth drawing.
            var r = r
            r.share = r.share.map { ($0 * 100).rounded() / 100 }
            return r
        }, percent: model.showsPercent, ring: model.ring, language: Language.shared.code)
        if look == drawn { return }
        drawn = look
        let spoken = look.readings.map(\.spoken).joined(separator: ", ")
        if look.readings.count == 1, let r = look.readings.first, r.rates == nil {
            button?.image = ringImage(r.share, alarm: r.alarm, ofClaude: r.figure.ofClaude, style: look.ring)
            button?.attributedTitle = NSAttributedString(string: look.percent ? " " + r.percent : "", attributes: [
                .font: NSFont.monospacedDigitSystemFont(ofSize: 12, weight: r.alarm ? .bold : .regular),
                .foregroundColor: r.alarm ? NSColor.systemOrange : NSColor.controlTextColor,
            ])
        } else {
            button?.image = barImage(look.readings, percent: look.percent, style: look.ring)
            button?.attributedTitle = NSAttributedString()
        }
        button?.toolTip = look.readings.count == 1 ? look.readings[0].figure.label : spoken
        button?.setAccessibilityValue(spoken)
    }

    private func addItem() -> NSStatusItem {
        let new = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        new.button?.imagePosition = .imageLeading
        new.button?.target = self
        new.button?.action = #selector(toggle)
        new.button?.setAccessibilityLabel("MonitorX")
        item = new
        return new
    }

    // MARK: Panel

    /// Opens the page of the figure clicked, Mac or Claude. With that page already open, closes the panel.
    @objc private func toggle() {
        let page = clicked().map { $0.ofClaude ? Section.claude : .monitor } ?? model.home
        if let flyout, model.section == page { return flyout.close() }
        model.section = page
        if flyout == nil { show() }
    }

    private func clicked() -> Figure? {
        guard let drawn, let button = item?.button else { return nil }
        if drawn.readings.count == 1 { return drawn.readings[0].figure }
        guard let event = NSApp.currentEvent, [.leftMouseDown, .leftMouseUp].contains(event.type), event.window == button.window,
              let picture = (button.cell as? NSButtonCell)?.imageRect(forBounds: button.bounds) else { return nil }
        return figure(at: button.convert(event.locationInWindow, from: nil).x - picture.minX, drawn.readings, percent: drawn.percent)
    }

    private func view(_ room: CGFloat) -> PanelView {
        PanelView(model: model, room: room, open: { [weak self] path in
            NSWorkspace.shared.open(URL(string: base.replacingOccurrences(of: "127.0.0.1", with: "localhost") + path + (Language.shared.chosen.map { "?lang=\($0)" } ?? ""))!)
            self?.flyout?.close()
        }, start: { [weak self] in self?.agent.ensure { self?.refresh() } }, turn: { [weak self] in self?.turn($0, $1) }, quit: { NSApp.terminate(nil) })
    }

    /// The content exists only while the panel is open, to keep the idle app small.
    private func show(tries: Int = 20) {
        guard flyout == nil else { return }
        let button = item?.button
        guard let screen = button?.window?.screen ?? NSScreen.main else { return }
        var icon = button.flatMap { b in b.window?.convertToScreen(b.convert(b.bounds, to: nil)) }
        // macOS takes a moment to place a new icon, and never does when the menu bar is full.
        if let place = icon, place.minY < screen.frame.midY {
            if tries > 0 { return DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.show(tries: tries - 1) } }
            icon = nil
        }
        // With no ring in sight, the panel hangs from the right end of the menu bar.
        let corner = NSRect(x: screen.visibleFrame.maxX, y: screen.visibleFrame.maxY, width: 0, height: 0)
        let f = Flyout(anchor: icon ?? corner, area: screen.visibleFrame, content: view((icon ?? corner).minY - screen.visibleFrame.minY - 14))
        f.onClose = { [weak self] in self?.closed() }
        flyout = f
        lastUsage = .distantPast
        devices.forget()
        refresh()
        schedule()
        // Clicks on the icon are left to toggle().
        outsideClicks = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self, icon] _ in
            if icon?.contains(NSEvent.mouseLocation) != true { self?.flyout?.close() }
        }
        f.makeKeyAndOrderFront(nil)
        DispatchQueue.main.async { [weak self] in if self?.flyout != nil { button?.highlight(true) } }
    }

    private func closed() {
        outsideClicks.map(NSEvent.removeMonitor)
        outsideClicks = nil
        flyout?.contentView = nil
        flyout = nil
        if model.hidden { return NSApp.terminate(nil) }
        item?.button?.highlight(false)
        schedule()
    }
}

let app = NSApplication.shared
if let i = CommandLine.arguments.firstIndex(of: "--snapshot"), i + 1 < CommandLine.arguments.count {
    snapshot(to: CommandLine.arguments[i + 1])
    exit(0)
}
let panel = Panel()
app.delegate = panel
app.setActivationPolicy(.accessory)
app.run()
