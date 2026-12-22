// What can be personalized in the panel: its cards and their order, the colors, and how often it refreshes.
import SwiftUI

/// The colors of the figures. Yellow, orange and red are kept for warnings.
enum Theme: String, CaseIterable, Identifiable {
    case blue, green, violet, graphite
    var id: String { rawValue }
    var label: String {
        switch self {
        case .blue: tr("Blue", "Azul")
        case .green: tr("Green", "Verde")
        case .violet: tr("Violet", "Violeta")
        case .graphite: tr("Graphite", "Grafito")
        }
    }
    /// Main, second and third.
    var tints: [Tint] {
        let blue = Tint(0x5cb8ff, 0x2f7df6), violet = Tint(0xa78bfa, 0x7c5cf0), teal = Tint(0x5eead4, 0x14b8a6), green = Tint(0x6ee7a0, 0x1fae5b)
        switch self {
        case .blue: return [blue, violet, teal]
        case .green: return [green, blue, violet]
        case .violet: return [violet, teal, blue]
        case .graphite: return [Tint(0xb4bcc8, 0x7d8794), blue, teal]
        }
    }
    /// Bars: apps, and macOS itself.
    var bars: (Color, Color) {
        switch self {
        case .blue: (Color(light: 0x257de0, dark: 0x338ced), Color(light: 0x7cc4f5, dark: 0x8fd0fb))
        case .green: (Color(light: 0x168a48, dark: 0x25a85b), Color(light: 0x74d39b, dark: 0x9be8ba))
        case .violet: (Color(light: 0x6d4be0, dark: 0x8468f0), Color(light: 0xb7a5f7, dark: 0xcabdfc))
        case .graphite: (Color(light: 0x626c78, dark: 0x8b95a2), Color(light: 0xa9b2bd, dark: 0xcbd2da))
        }
    }
}

/// Observable, so open views redraw when it changes.
@Observable final class Look {
    static let shared = Look()
    var theme = Theme(rawValue: UserDefaults.standard.string(forKey: "theme") ?? "") ?? .blue {
        didSet { UserDefaults.standard.set(theme.rawValue, forKey: "theme") }
    }
}

enum CardKind: String, CaseIterable, Identifiable {
    case memory, cpu, gpu, disk, network, battery, power, traffic, volumes, bluetooth, netDetail, apps
    var id: String { rawValue }
    /// Takes the whole width.
    var wide: Bool { [.volumes, .bluetooth, .netDetail, .apps].contains(self) }
    var label: String {
        switch self {
        case .memory: tr("Memory", "Memoria")
        case .cpu: "CPU"
        case .gpu: "GPU"
        case .disk: tr("Disk", "Disco")
        case .network: tr("Network", "Red")
        case .power: tr("Power", "Energía")
        case .battery: tr("Battery", "Batería")
        case .traffic: tr("Data today", "Datos de hoy")
        case .volumes: tr("Other disks", "Otros discos")
        case .bluetooth: "Bluetooth"
        case .netDetail: tr("Network detail", "Detalle de red")
        case .apps: tr("Top apps", "Apps que más usan")
        }
    }
    var icon: String {
        switch self {
        case .memory: "memorychip"
        case .cpu: "cpu"
        case .gpu: "square.3.layers.3d"
        case .disk: "internaldrive"
        case .network: "network"
        case .power: "bolt"
        case .battery: "battery.75percent"
        case .traffic: "arrow.up.arrow.down"
        case .volumes: "externaldrive"
        case .bluetooth: "dot.radiowaves.left.and.right"
        case .netDetail: "point.3.connected.trianglepath.dotted"
        case .apps: "square.grid.2x2"
        }
    }

    /// Cards in rows: two narrow ones side by side, and one alone when no partner follows.
    static func rows(_ cards: [CardKind]) -> [[CardKind]] {
        cards.reduce(into: []) { rows, card in
            if !card.wide, let last = rows.last, last.count == 1, !last[0].wide { rows[rows.count - 1].append(card) } else { rows.append([card]) }
        }
    }
}

/// The cards of the monitor in the chosen order, and the hidden ones.
struct CardLayout: Equatable {
    static let standard = CardLayout(order: CardKind.allCases, hidden: [.power, .traffic, .netDetail])
    var order: [CardKind], hidden: Set<CardKind>
    var visible: [CardKind] { order.filter { !hidden.contains($0) } }

    init(order: [CardKind], hidden: Set<CardKind>) { (self.order, self.hidden) = (order, hidden) }

    /// From `memory,cpu,-gpu`, where `-` is hidden. Cards the text does not know keep their usual state, at the end.
    init(_ text: String) {
        self.init(order: [], hidden: [])
        for word in text.split(separator: ",") {
            guard let card = CardKind(rawValue: word.hasPrefix("-") ? String(word.dropFirst()) : String(word)), !order.contains(card) else { continue }
            order.append(card)
            if word.hasPrefix("-") { hidden.insert(card) }
        }
        for card in CardLayout.standard.order where !order.contains(card) {
            order.append(card)
            if CardLayout.standard.hidden.contains(card) { hidden.insert(card) }
        }
    }
    var text: String { order.map { (hidden.contains($0) ? "-" : "") + $0.rawValue }.joined(separator: ",") }

    mutating func move(_ card: CardKind, by step: Int) {
        guard let i = order.firstIndex(of: card), order.indices.contains(i + step) else { return }
        order.swapAt(i, i + step)
    }
}

struct BackButton: View {
    var title = tr("Settings", "Ajustes")
    var action: () -> Void
    var body: some View {
        Button(action: action) {
            Label(title, systemImage: "chevron.left").labelStyle(Tight())
                .font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary).contentShape(.rect)
        }
        .buttonStyle(.plain).padding(.leading, 4).frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct Block<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 8) { content }
            .padding(12).frame(maxWidth: .infinity, alignment: .leading).background(Color.card, in: .rect(cornerRadius: 12))
    }
}

struct PaceRow: View {
    var title: String, value: Binding<Int>, choices: [Int]
    var body: some View {
        HStack {
            Text(title).lineLimit(1).minimumScaleFactor(0.8)
            Spacer()
            Picker("", selection: value) { ForEach(choices, id: \.self) { Text("\($0) s").tag($0) } }
                .pickerStyle(.segmented).controlSize(.small).labelsHidden().fixedSize()
        }
    }
}

/// What the menu bar shows. The menu bar itself is the preview.
struct BarView: View {
    @Bindable var model: Model
    var back: () -> Void

    var body: some View {
        VStack(spacing: 8) {
            BackButton(action: back)
            Block {
                toggle(tr("Show in the menu bar", "Mostrar en la barra"), Binding(get: { !model.hidden }, set: { model.hidden = !$0 }))
                if model.hidden {
                    note(tr("To see this panel, open MonitorX from Spotlight or Applications.", "Para ver este panel, abre MonitorX desde Spotlight o Aplicaciones."))
                } else {
                    if model.parts.mac { HStack(spacing: 5) { ForEach(Figure.mac) { chip($0) } } }
                    if model.parts.claude { HStack(spacing: 5) { ForEach(Figure.claude) { chip($0) } } }
                    note(tr("Choose one or several.", "Elige uno o varios."))
                }
            }
            if !model.hidden {
                Block {
                    HStack { Text(tr("Mac ring", "Rueda del Mac")); Spacer(); HStack(spacing: 4) { ForEach(RingStyle.allCases) { style($0) } } }
                    Divider()
                    toggle(tr("Show the percentage", "Mostrar el porcentaje"), $model.showsPercent)
                    Divider()
                    PaceRow(title: tr("Refresh every", "Actualizar cada"), value: $model.barPace, choices: [15, 30, 60])
                }
            }
        }
        .font(.system(size: 13))
    }

    private func toggle(_ title: String, _ on: Binding<Bool>) -> some View {
        HStack { Text(title); Spacer(); Toggle("", isOn: on).toggleStyle(.switch).controlSize(.small).labelsHidden().accessibilityLabel(title) }.frame(minHeight: 20)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }

    private func chip(_ f: Figure) -> some View {
        let on = model.figures.contains(f)
        return Button { model.toggle(f) } label: {
            Text(f.label).font(.system(size: 11, weight: .medium)).lineLimit(1).minimumScaleFactor(0.8).foregroundStyle(on ? Color.primary : .secondary)
                .frame(maxWidth: .infinity, minHeight: 24)
                .background(on ? Color.primary.opacity(0.2) : Color.primary.opacity(0.06), in: .rect(cornerRadius: 7)).contentShape(.rect)
        }
        .buttonStyle(.plain).accessibilityAddTraits(on ? .isSelected : [])
    }

    private func style(_ s: RingStyle) -> some View {
        let on = model.ring == s
        return Button { model.ring = s } label: {
            Image(nsImage: ringImage(0.7, style: s)).foregroundStyle(on ? Color.primary : .secondary)
                .frame(width: 34, height: 28)
                .background(on ? Color.primary.opacity(0.18) : .clear, in: .rect(cornerRadius: 7)).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .help(s.label)
        .accessibilityLabel(s.label)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

struct LookView: View {
    @Bindable var model: Model
    var back: () -> Void
    @Bindable private var look = Look.shared

    static let previewWidth: CGFloat = 200
    static func hasPreview(_ model: Model) -> Bool { model.parts.mac ? model.now != nil : model.usage != nil }

    var body: some View {
        VStack(spacing: 8) {
            BackButton(action: back)
            HStack(alignment: .top, spacing: 10) {
                if LookView.hasPreview(model) { preview }
                options.frame(width: 316)
            }
        }
        .font(.system(size: 13))
    }

    /// The panel itself, smaller and with its live figures.
    private var preview: some View {
        let scale = (LookView.previewWidth - 12) / 316
        return VStack(alignment: .leading, spacing: 6) {
            Text(tr("Preview", "Vista previa")).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary)
            Shrunk(scale: scale) {
                Group {
                    if model.parts.mac, let n = model.now {
                        MonitorView(n: n, connection: model.connection, extras: model.extras, cards: model.cards.visible)
                    } else if let u = model.usage { ClaudeView(u: u) }
                }
                .frame(width: 316).fixedSize().scaleEffect(scale, anchor: .topLeading)
            }
        }
        .padding(6).background(Color.primary.opacity(0.04), in: .rect(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).stroke(Color.primary.opacity(0.1)) }
        .allowsHitTesting(false).accessibilityHidden(true)
    }

    private var options: some View {
        VStack(spacing: 8) {
            Block {
                HStack {
                    Text(tr("Color", "Color"))
                    Spacer()
                    ForEach(Theme.allCases) { swatch($0) }
                }
                Divider()
                PaceRow(title: tr("Refresh the panel every", "Actualizar el panel cada"), value: $model.pace, choices: [2, 5, 10])
            }
            if model.parts.mac {
                Block {
                    HStack {
                        Text(tr("Cards of the monitor", "Tarjetas del Mac")).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary)
                        Spacer()
                        if model.cards != .standard {
                            Button(tr("Reset", "Restablecer")) { model.cards = .standard }.buttonStyle(.plain).font(.system(size: 11, weight: .medium)).foregroundStyle(Color.accent1)
                        }
                    }
                    ForEach(model.cards.order) { line($0) }
                }
            }
        }
    }

    private func swatch(_ t: Theme) -> some View {
        let on = look.theme == t
        return Button { look.theme = t } label: {
            Circle().fill(LinearGradient(colors: [t.tints[0].from, t.tints[0].to], startPoint: .top, endPoint: .bottom)).frame(width: 16, height: 16)
                .padding(3).overlay { Circle().stroke(on ? Color.primary.opacity(0.7) : .clear, lineWidth: 1.5) }.contentShape(.circle)
        }
        .buttonStyle(.plain).help(t.label).accessibilityLabel(t.label).accessibilityAddTraits(on ? .isSelected : [])
    }

    private func line(_ card: CardKind) -> some View {
        let shown = !model.cards.hidden.contains(card)
        return HStack(spacing: 8) {
            Image(systemName: card.icon).font(.system(size: 11)).foregroundStyle(.secondary).frame(width: 18)
            Text(card.label).foregroundStyle(shown ? .primary : .secondary)
            if let n = model.now, shown, !MonitorView.has(card, n, model.extras) {
                Text(tr("none", "no hay")).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize()
                    .help(tr("It appears when something is connected.", "Aparece cuando hay algo conectado."))
            }
            Spacer()
            arrow(card, "chevron.up", -1, tr("Move \(card.label) up", "Subir \(card.label)"), card == model.cards.order.first)
            arrow(card, "chevron.down", 1, tr("Move \(card.label) down", "Bajar \(card.label)"), card == model.cards.order.last)
            Toggle("", isOn: Binding(get: { shown }, set: { if $0 { model.cards.hidden.remove(card) } else { model.cards.hidden.insert(card) } }))
                .toggleStyle(.switch).controlSize(.mini).labelsHidden().accessibilityLabel(card.label)
        }
        .frame(height: 20)
    }

    private func arrow(_ card: CardKind, _ icon: String, _ step: Int, _ label: String, _ disabled: Bool) -> some View {
        Button { withAnimation(.snappy(duration: 0.2)) { model.cards.move(card, by: step) } } label: {
            Image(systemName: icon).font(.system(size: 10, weight: .semibold)).frame(width: 20, height: 20)
                .background(Color.primary.opacity(0.08), in: .rect(cornerRadius: 5)).contentShape(.rect)
        }
        .buttonStyle(.plain).disabled(disabled).opacity(disabled ? 0.35 : 1).help(label).accessibilityLabel(label)
    }
}

/// As tall as its content, up to `limit`; then the content scrolls.
struct Capped: Layout {
    var limit: CGFloat
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let ideal = subviews[0].sizeThatFits(ProposedViewSize(width: proposal.width, height: nil))
        return CGSize(width: ideal.width, height: min(ideal.height, limit))
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews[0].place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

/// Takes the room of its content once scaled down; the content does the scaling, from its top left corner.
struct Shrunk: Layout {
    var scale: CGFloat
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let full = subviews[0].sizeThatFits(.unspecified)
        return CGSize(width: full.width * scale, height: full.height * scale)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews[0].place(at: bounds.origin, proposal: .unspecified)
    }
}
