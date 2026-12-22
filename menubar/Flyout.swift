// The panel under the menu bar icon: rounded and flat, without the arrow every NSPopover draws.
import AppKit
import SwiftUI

final class Flyout: NSPanel {
    private static let radius = 14.0
    private let anchor: NSRect
    private let area: NSRect
    private let host: NSHostingView<AnyView>
    var onClose: (() -> Void)?

    /// `anchor` is the icon's frame on screen, `area` the usable part of that screen.
    init(anchor: NSRect, area: NSRect, content: some View) {
        self.anchor = anchor
        self.area = area
        host = NSHostingView(rootView: AnyView(EmptyView()))
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        level = .popUpMenu
        collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary, .ignoresCycle]

        let glass = NSVisualEffectView()
        glass.material = .popover
        glass.state = .active
        glass.maskImage = Flyout.mask
        host.sizingOptions = []
        host.autoresizingMask = [.width, .height]
        glass.addSubview(host)
        contentView = glass
        host.frame = glass.bounds
        host.rootView = AnyView(content.fixedSize().onGeometryChange(for: CGSize.self) { $0.size } action: { [weak self] in self?.fit($0) })
        fit(NSHostingController(rootView: content.fixedSize()).sizeThatFits(in: CGSize(width: 10_000, height: 10_000)))
    }

    /// Hangs from the menu bar, its right edge on that of the icon, like the ones of macOS: sections of different height grow downwards.
    private func fit(_ size: CGSize) {
        guard size.width > 0, size.height > 0 else { return }
        let x = max(area.minX + 8, min(anchor.maxX, area.maxX - 8) - size.width)
        setFrame(NSRect(x: x.rounded(), y: (anchor.minY - 6 - size.height).rounded(), width: size.width, height: size.height), display: true)
        invalidateShadow()
    }

    override var canBecomeKey: Bool { true }
    /// Another window or app took over. The focus also flickers while the panel opens, so look again before closing.
    override func resignKey() {
        super.resignKey()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self] in
            if let self, !self.isKeyWindow { self.close() }
        }
    }
    override func cancelOperation(_ sender: Any?) { close() }
    override func close() {
        guard let done = onClose else { return }
        onClose = nil
        super.close()
        done()
    }

    private static let mask: NSImage = {
        let side = radius * 2 + 1
        let image = NSImage(size: NSSize(width: side, height: side), flipped: false) { r in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: r, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }()
}
