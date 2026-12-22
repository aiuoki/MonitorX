import SwiftUI

extension Color {
    init(light: UInt32, dark: UInt32) {
        self.init(nsColor: NSColor(name: nil) { a in
            let v = a.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light
            return NSColor(srgbRed: CGFloat(v >> 16 & 255) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: 1)
        })
    }
    // The series and status colors of the pages.
    static var accent1: Color { Look.shared.theme.bars.0 }
    static var accent2: Color { Look.shared.theme.bars.1 }
    static let green1 = Color(light: 0x00b894, dark: 0x00a888)
    static let yellowS = Color(light: 0xfbb315, dark: 0xfbb315)
    static let redS = Color(light: 0xdc3c3d, dark: 0xe5484d)
    static let card = Color.primary.opacity(0.06)
    static let track = Color.primary.opacity(0.12)
}

/// The two ends of a ring's gradient.
struct Tint {
    let from: Color, to: Color
    init(_ from: UInt32, _ to: UInt32) { (self.from, self.to) = (Color(light: from, dark: from), Color(light: to, dark: to)) }
    static var main: Tint { Look.shared.theme.tints[0] }
    static var second: Tint { Look.shared.theme.tints[1] }
    static var third: Tint { Look.shared.theme.tints[2] }
    static let yellow = Tint(0xffd866, 0xf5a90f), orange = Tint(0xffb86b, 0xf0782a), red = Tint(0xff9f5a, 0xf0444c)
    /// The levels of the usage bars on the Claude page.
    static func level(_ percent: Double) -> Tint { percent >= 90 ? .red : percent >= 75 ? .orange : percent >= 50 ? .yellow : .main }
}

struct Ring<Center: View>: View {
    var parts: [(Double, Tint)]
    var size: CGFloat = 60, width: CGFloat = 8
    @ViewBuilder var center: Center

    var body: some View {
        // Nearly full, a small gap stays between the rounded ends. At 100% the ring closes.
        let full = parts.reduce(0) { $0 + $1.0 } >= 0.995
        let most = full ? 1 : 1 - width / (.pi * (size - width)) - 0.02
        ZStack {
            Circle().stroke(Color.primary.opacity(0.1), lineWidth: width)
            // The last part first, so that each rounded end lies over the next color.
            ForEach(Array(parts.indices.reversed()), id: \.self) { i in
                let from = min(max(parts[..<i].reduce(0) { $0 + $1.0 }, 0), most), to = min(max(from + parts[i].0, from), most)
                Circle()
                    .trim(from: from, to: to)
                    .stroke(full && parts.count == 1 ? loop(parts[i].1) : gradient(parts[i].1, from, to), style: StrokeStyle(lineWidth: width, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                    .shadow(color: .black.opacity(parts.count > 1 ? 0.3 : 0), radius: 1.5)
            }
            center
        }
        .padding(width / 2).frame(width: size, height: size)
    }

    /// Goes and comes back, so that a closed ring has no seam.
    private func loop(_ t: Tint) -> AngularGradient { AngularGradient(colors: [t.from, t.to, t.from], center: .center) }

    /// Runs along the part. Past its end the color holds, for the rounded cap; the one at the start wraps around.
    private func gradient(_ t: Tint, _ from: Double, _ to: Double) -> AngularGradient {
        let turn = Angle.degrees(360)
        let hold = to + (1 - (to - from)) / 2
        return AngularGradient(stops: [.init(color: t.from, location: 0), .init(color: t.to, location: to - from), .init(color: t.to, location: hold - from), .init(color: t.from, location: hold - from), .init(color: t.from, location: 1)],
                               center: .center, startAngle: turn * from, endAngle: turn * (from + 1))
    }
}

struct RingIcon: View {
    var name: String, tint: Tint
    var body: some View { Image(systemName: name).font(.system(size: 14, weight: .medium)).foregroundStyle(tint.to) }
}

struct Card<Content: View>: View {
    var title: String, icon: String
    var height: CGFloat = 98
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label(title, systemImage: icon).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary).labelStyle(Tight())
            content
        }
        .padding(10)
        .frame(maxWidth: .infinity, minHeight: height, maxHeight: .infinity, alignment: .topLeading)
        .background(Color.card, in: .rect(cornerRadius: 12))
        .accessibilityElement(children: .combine)
    }
}

struct Tight: LabelStyle {
    var spacing: CGFloat = 5
    func makeBody(configuration c: Configuration) -> some View { HStack(spacing: spacing) { c.icon; c.title } }
}

struct Big: View {
    var text: String
    var body: some View { Text(text).font(.system(size: 21, weight: .semibold).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.7) }
}

struct Note: View {
    var text: String
    var body: some View { Text(text).font(.system(size: 11).monospacedDigit()).foregroundStyle(.secondary).lineLimit(1).minimumScaleFactor(0.8) }
}

/// A bar per core: apps below, macOS itself above. The pointer shows the figures of one.
struct CoreBars: View {
    var total: [Double], system: [Double]
    @State var hovered: Int?
    private let height = 30.0, bubble = 104.0

    var body: some View {
        HStack(spacing: 2) {
            ForEach(total.indices, id: \.self) { i in
                let (apps, own) = split(i)
                VStack(spacing: 0) {
                    Spacer(minLength: 0)
                    Rectangle().fill(Color.accent2).frame(height: height * own / 100)
                    Rectangle().fill(Color.accent1).frame(height: max(1, height * apps / 100))
                }
                .frame(height: height).background(Color.track).clipShape(.rect(cornerRadius: 2))
                .opacity(hovered == nil || hovered == i ? 1 : 0.45)
            }
        }
        .overlay {
            GeometryReader { g in
                Color.clear.contentShape(.rect).onContinuousHover { phase in
                    if case .active(let p) = phase, !total.isEmpty {
                        hovered = min(max(Int(p.x / g.size.width * Double(total.count)), 0), total.count - 1)
                    } else { hovered = nil }
                }
                if let i = hovered, total.indices.contains(i) {
                    let x = g.size.width * (Double(i) + 0.5) / Double(total.count)
                    figures(i).offset(x: min(max(x - bubble / 2, 0), g.size.width - bubble), y: -59).allowsHitTesting(false)
                }
            }
        }
        .accessibilityLabel(tr("Use of each core", "Uso de cada núcleo"))
    }

    private func split(_ i: Int) -> (apps: Double, own: Double) {
        let own = system.indices.contains(i) ? min(system[i], 100) : 0
        return (min(max(total[i] - own, 0), 100 - own), own)
    }

    private func figures(_ i: Int) -> some View {
        let (apps, own) = split(i)
        return VStack(spacing: 2) {
            line(nil, tr("Core \(i + 1)", "Núcleo \(i + 1)"), total[i]).fontWeight(.semibold)
            line(.accent1, "Apps", apps)
            line(.accent2, tr("System", "Sistema"), own)
        }
        .font(.system(size: 10).monospacedDigit()).padding(6).frame(width: bubble, height: 54)
        .background(Color(light: 0xffffff, dark: 0x3a3a3a), in: .rect(cornerRadius: 7)).shadow(color: .black.opacity(0.25), radius: 4, y: 1)
    }

    private func line(_ color: Color?, _ name: String, _ value: Double) -> some View {
        HStack(spacing: 4) {
            if let color { Circle().fill(color).frame(width: 6, height: 6) }
            Text(name)
            Spacer(minLength: 0)
            Text(pct(value))
        }
    }
}

// MARK: Monitor

struct MonitorView: View {
    var n: Now
    var connection: Connection?
    var extras: Extras
    var cards: [CardKind]
    @State private var byCPU = false

    var body: some View {
        VStack(spacing: 8) {
            Grid(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(CardKind.rows(cards.filter(has)), id: \.self) { row in
                    GridRow { ForEach(row) { card($0).gridCellColumns(row.count == 1 ? 2 : 1) } }
                }
            }
            if cards.isEmpty {
                Text(tr("Every card is hidden. Choose them in Settings.", "Todas las tarjetas están ocultas. Elígelas en Ajustes."))
                    .font(.system(size: 12)).foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 120)
            }
        }
    }

    /// Cards about something this Mac does not have now are left out.
    private func has(_ card: CardKind) -> Bool { MonitorView.has(card, n, extras) }

    static func has(_ card: CardKind, _ n: Now, _ extras: Extras) -> Bool {
        switch card {
        case .battery: n.battery != nil
        case .volumes: !extras.volumes.isEmpty
        case .bluetooth: !extras.bluetooth.isEmpty
        case .netDetail: extras.network != nil
        default: true
        }
    }

    @ViewBuilder private func card(_ kind: CardKind) -> some View {
        switch kind {
        case .memory: memory
        case .cpu: cpu
        case .gpu: gpu
        case .disk: disk
        case .network: network
        case .power: power
        case .battery: battery
        case .traffic: traffic
        case .volumes: volumes
        case .bluetooth: bluetooth
        case .netDetail: netDetail
        case .apps: apps
        }
    }

    private var memory: some View {
        let t = max(n.memTotal, 1)
        return Card(title: tr("Memory", "Memoria"), icon: "memorychip") {
            HStack(alignment: .top, spacing: 4) {
                VStack(alignment: .leading, spacing: 3) {
                    Big(text: pct(n.memShare * 100))
                    Note(text: "\(gb(n.memUsed).replacing(" GB", with: "")) / \(gb(n.memTotal, 0))")
                    Note(text: "Swap \(gb(n.swapUsed))")
                }
                Spacer(minLength: 0)
                Ring(parts: [(n.memory.app / t, .main), (n.memory.wired / t, .second), (n.memory.compressed / t, .third)]) {
                    if !n.strained { RingIcon(name: "memorychip", tint: .third) } else {
                        Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 13)).foregroundStyle(n.pressure == "critical" ? Color.redS : .yellowS)
                    }
                }
                .padding(.top, -10)
            }
            .help(tr("From the top, clockwise: apps \(gb(n.memory.app)), system \(gb(n.memory.wired)), compressed \(gb(n.memory.compressed)). Pressure: \(n.pressure).",
                     "Desde arriba, en sentido horario: apps \(gb(n.memory.app)), sistema \(gb(n.memory.wired)), comprimida \(gb(n.memory.compressed)). Presión: \(pressure)."))
        }
    }

    private var pressure: String { ["normal": "normal", "warning": "alta", "critical": "crítica"][n.pressure] ?? n.pressure }

    private var cpu: some View {
        Card(title: "CPU", icon: "cpu") {
            HStack(alignment: .firstTextBaseline) {
                Big(text: pct(n.cpu))
                Spacer(minLength: 0)
                if let t = n.cpuTemp { Note(text: "\(Int(t.rounded()))°C") }
            }
            CoreBars(total: n.cores ?? [], system: n.coresSystem ?? [])
        }
    }

    private func gauge(_ percent: Double?, _ notes: [String], _ icon: String, _ tint: Tint) -> some View {
        HStack(alignment: .top, spacing: 4) {
            VStack(alignment: .leading, spacing: 3) { Big(text: pct(percent)); ForEach(notes, id: \.self) { Note(text: $0) } }
            Spacer(minLength: 0)
            Ring(parts: [((percent ?? 0) / 100, tint)]) { RingIcon(name: icon, tint: tint) }.padding(.top, -10)
        }
    }

    private var gpu: some View {
        Card(title: "GPU", icon: "square.3.layers.3d") {
            gauge(n.gpu, n.gpuTemp.map { ["\(Int($0.rounded()))°C"] } ?? [], "square.3.layers.3d", .main)
        }
    }

    private var disk: some View {
        let used = n.diskShare.map { $0 * 100 }
        let notes = n.diskTotal.flatMap { t in n.diskFree.map { free in
            ["\(diskGB(t - free, unit: false)) / \(diskGB(t))", tr("\(diskGB(free)) free", "\(diskGB(free)) libres")]
        } } ?? []
        return Card(title: tr("Disk", "Disco"), icon: "internaldrive") {
            gauge(used, notes, "internaldrive", (used ?? 0) >= 95 ? .red : (used ?? 0) >= 90 ? .orange : .main)
        }
    }

    private var network: some View {
        Card(title: tr("Network", "Red"), icon: "network") {
            HStack(spacing: 10) {
                Label(rate(n.rx), systemImage: "arrow.down").help(tr("Download", "Bajada"))
                Label(rate(n.tx), systemImage: "arrow.up").help(tr("Upload", "Subida"))
            }
            .labelStyle(Tight(spacing: 2)).font(.system(size: 12, weight: .semibold).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.7)
            VStack(alignment: .leading, spacing: 3) {
                if let c = connection {
                    detail(c.kind.icon, c.kind.label, tr("Connection", "Conexión"))
                    detail("globe", c.publicIP ?? "–", tr("Public IP address", "Dirección IP pública"))
                    detail("house", c.privateIP ?? "–", tr("Private IP address", "Dirección IP privada"))
                } else {
                    detail("wifi.slash", tr("No connection", "Sin conexión"), tr("Connection", "Conexión"))
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func detail(_ icon: String, _ text: String, _ help: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: icon).font(.system(size: 10)).foregroundStyle(.secondary).frame(width: 13)
            Note(text: text)
        }
        .help(help).accessibilityElement(children: .ignore).accessibilityLabel("\(help): \(text)")
    }

    private var power: some View {
        Card(title: tr("Power", "Energía"), icon: "bolt") {
            Big(text: n.watts.map { String(format: "%.1f W", locale: .current, $0) } ?? "–")
            if let b = n.battery { Note(text: b.plugged ? tr("Plugged in", "Enchufado") : tr("On battery", "Con batería")) }
        }
    }

    private var battery: some View {
        let b = n.battery, d = extras.battery
        let state: String? = b?.charging == true ? d?.minutesLeft.map { tr("Full in \(span($0))", "Llena en \(span($0))") } ?? tr("Charging", "Cargando")
            : b?.plugged == true ? tr("Not charging", "Sin cargar") : d?.minutesLeft.map { tr("\(span($0)) left", "Quedan \(span($0))") }
        let health = [d?.health.map { tr("Health", "Salud") + " " + pct($0) }, d?.cycles.map { tr("\($0) cycles", "\($0) ciclos") }]
        let electric = [d?.celsius.map { String(format: "%.1f °C", locale: .current, $0) }, d?.volts.map { String(format: "%.1f V", locale: .current, $0) }]
        return Card(title: CardKind.battery.label, icon: b?.charging == true ? "battery.100percent.bolt" : CardKind.battery.icon) {
            Big(text: pct(b?.percent))
            VStack(alignment: .leading, spacing: 3) {
                if let state { Note(text: state) }
                ForEach([health, electric].map { $0.compactMap { $0 }.joined(separator: " · ") }.filter { !$0.isEmpty }, id: \.self) { Note(text: $0) }
            }
        }
        .help(tr("Health: how much it holds compared with when it was new.", "Salud: cuánto carga en comparación con cuando era nueva."))
    }

    private func span(_ minutes: Int) -> String { minutes < 60 ? "\(minutes) min" : "\(minutes / 60) h \(minutes % 60) min" }

    private var traffic: some View {
        let t = extras.traffic
        return Card(title: CardKind.traffic.label, icon: CardKind.traffic.icon) {
            Big(text: t.map { size($0.today.rx + $0.today.tx) } ?? "–")
            if let t {
                VStack(alignment: .leading, spacing: 3) {
                    Note(text: "↓ \(size(t.today.rx))  ↑ \(size(t.today.tx))")
                    Note(text: tr("This month", "Este mes") + " " + size(t.month.rx + t.month.tx))
                }
            }
        }
        .help(tr("Everything this Mac has downloaded and uploaded while MonitorX was measuring, local network included.",
                 "Todo lo que este Mac ha bajado y subido mientras MonitorX medía, incluida la red local."))
    }

    private var volumes: some View {
        Card(title: CardKind.volumes.label, icon: CardKind.volumes.icon, height: 0) {
            VStack(spacing: 8) {
                ForEach(extras.volumes) { d in
                    let used = d.total - d.free, share = used / max(d.total, 1)
                    VStack(spacing: 3) {
                        HStack {
                            Text(d.name).lineLimit(1).truncationMode(.middle)
                            Spacer()
                            Text("\(size(used)) / \(size(d.total))").monospacedDigit().foregroundStyle(.secondary)
                        }
                        .font(.system(size: 12))
                        bar(share, share >= 0.95 ? .redS : .accent1)
                    }
                    .help(tr("\(size(d.free)) free", "\(size(d.free)) libres"))
                }
            }
        }
    }

    private var bluetooth: some View {
        Card(title: CardKind.bluetooth.label, icon: CardKind.bluetooth.icon, height: 0) {
            VStack(spacing: 6) {
                ForEach(extras.bluetooth) { d in
                    HStack(spacing: 6) {
                        Image(systemName: d.icon).font(.system(size: 11)).foregroundStyle(.secondary).frame(width: 16)
                        Text(d.name).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: 8)
                        if d.levels.isEmpty { Text(tr("Connected", "Conectado")).foregroundStyle(.secondary) }
                        ForEach(d.levels, id: \.part) { l in
                            Text(part(l.part) + "\(l.percent)%").monospacedDigit().foregroundStyle(l.percent <= 15 ? AnyShapeStyle(Color.redS) : AnyShapeStyle(.secondary)).fixedSize()
                        }
                    }
                    .font(.system(size: 12))
                }
            }
        }
    }

    private func part(_ p: BluetoothDevice.Part) -> String {
        switch p {
        case .main: ""
        case .left: tr("L ", "I ")
        case .right: tr("R ", "D ")
        case .box: tr("Case ", "Estuche ")
        }
    }

    private var netDetail: some View {
        Card(title: CardKind.netDetail.label, icon: CardKind.netDetail.icon, height: 0) {
            if let d = extras.network {
                VStack(spacing: 4) {
                    fact(tr("Interface", "Interfaz"), d.interface)
                    fact(tr("Subnet mask", "Máscara de subred"), d.mask ?? "–")
                    fact(tr("Router", "Router"), d.router ?? "–")
                    fact("DNS", d.dns.isEmpty ? "–" : d.dns.prefix(2).joined(separator: ", "))
                    ForEach(d.others) { fact($0.id, $0.address) }
                }
            }
        }
    }

    private func fact(_ name: String, _ value: String) -> some View {
        HStack {
            Text(name).foregroundStyle(.secondary)
            Spacer(minLength: 8)
            Text(value).monospacedDigit().lineLimit(1).truncationMode(.middle).textSelection(.enabled)
        }
        .font(.system(size: 12))
    }

    private func bar(_ share: Double, _ color: Color) -> some View {
        GeometryReader { g in
            Capsule().fill(Color.track)
            Capsule().fill(color).frame(width: max(3, g.size.width * min(share, 1)))
        }
        .frame(height: 3)
    }

    private var apps: some View {
        let list = byCPU ? n.topCpu : n.top
        let most = list.map { byCPU ? $0.cpu : $0.memory }.max() ?? 1
        return VStack(alignment: .leading, spacing: 7) {
            HStack {
                Text(CardKind.apps.label).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary)
                Spacer()
                Picker("", selection: $byCPU) { Text(tr("Memory", "Memoria")).tag(false); Text("CPU").tag(true) }
                    .pickerStyle(.segmented).controlSize(.small).labelsHidden().fixedSize()
            }
            ForEach(list) { a in
                let v = byCPU ? a.cpu : a.memory
                VStack(spacing: 3) {
                    HStack {
                        Text(a.name).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Text(byCPU ? pct(a.cpu) : gb(a.memory)).monospacedDigit().foregroundStyle(.secondary)
                    }
                    .font(.system(size: 12))
                    bar(v / max(most, 0.001), .accent1)
                }
            }
        }
        .padding(10)
        .background(Color.card, in: .rect(cornerRadius: 12))
    }
}

// MARK: Claude

/// Says that Claude Code is missing or signed out, with a button that helps.
struct SetupNotice: View {
    var setup: Usage.Setup

    var body: some View {
        let signIn = setup.need == "signin"
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: signIn ? "person.crop.circle.badge.exclamationmark" : "exclamationmark.triangle.fill").foregroundStyle(Color.orange)
            VStack(alignment: .leading, spacing: 6) {
                Text(title(signIn)).font(.system(size: 12, weight: .semibold))
                Text(text(signIn)).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Button(signIn ? tr("Sign in…", "Iniciar sesión…") : tr("How to install it…", "Cómo instalarlo…")) { signIn ? ClaudeCode.signIn(setup.command) : ClaudeCode.openGuide() }
                    .controlSize(.small)
            }
            Spacer(minLength: 0)
        }
        .padding(10)
        .background(Color.card, in: .rect(cornerRadius: 12))
    }

    private func title(_ signIn: Bool) -> String {
        if signIn { return tr("Claude Code is not signed in", "Claude Code no tiene la sesión iniciada") }
        return setup.used ? tr("Claude Code for the terminal is missing", "Falta Claude Code para la terminal") : tr("Claude Code was not found", "No se encontró Claude Code")
    }

    private func text(_ signIn: Bool) -> String {
        if signIn { return tr("Sign in once in the terminal, with your plan, to see the exact percentages.", "Inicia sesión una vez en la terminal, con tu plan, para ver los porcentajes exactos.") }
        return setup.used
            ? tr("Your spending already shows. The exact plan percentages need the terminal version too; until then they are an estimate.", "Tu gasto ya se ve. Los porcentajes exactos del plan necesitan también la versión de terminal; hasta entonces son una estimación.")
            : tr("This section measures its use. If you do not use it, you can turn it off in Settings.", "Esta sección mide su uso. Si no lo usas, puedes desactivarla en Ajustes.")
    }
}

struct ClaudeView: View {
    var u: Usage

    var body: some View {
        VStack(spacing: 8) {
            if let setup = u.setup { SetupNotice(setup: setup) }
            HStack(spacing: 8) {
                limit("five_hour", tr("5 hours", "5 horas"), "HHmm")
                limit("seven_day", tr("Week", "Semana"), "EEEHHmm")
            }
            HStack(spacing: 5) {
                let live = u.rows.contains { $0.source == "live" }
                Image(systemName: live ? "checkmark.seal.fill" : "questionmark.circle").foregroundStyle(live ? Color.green1 : .secondary)
                Text(live ? tr("Exact, from Claude Code · \(ago(u.readAt ?? 0))", "Exacto, de Claude Code · \(ago(u.readAt ?? 0))")
                          : tr("Estimated from this Mac's use", "Estimado según el uso de este Mac"))
                Spacer()
            }
            .font(.system(size: 11)).foregroundStyle(.secondary).padding(.horizontal, 4)
            HStack(spacing: 8) {
                total(tr("Today", "Hoy"), "calendar", u.days.last?.cost ?? 0, u.days.last?.tokens ?? 0)
                total(tr("This month", "Este mes"), "calendar.badge.clock", u.month.cost, u.month.tokens)
            }
            week
        }
    }

    private func limit(_ key: String, _ title: String, _ format: String) -> some View {
        let r = u.row(key)
        return VStack(spacing: 8) {
            Text(title).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary)
            Ring(parts: [((r?.percent ?? 0) / 100, .level(r?.percent ?? 0))], size: 104, width: 11) {
                VStack(spacing: 0) {
                    Text((r?.source == "live" ? "" : "≈") + pct(r?.percent)).font(.system(size: 22, weight: .semibold).monospacedDigit())
                    Text(tr("used", "usado")).font(.system(size: 10)).foregroundStyle(.secondary)
                }
            }
            Note(text: r?.resetsAt.map { tr("Resets \(date($0, format))", "Se reinicia \(date($0, format))") } ?? tr("Starts when you use it", "Empieza al usarlo"))
        }
        .padding(10).frame(maxWidth: .infinity)
        .background(Color.card, in: .rect(cornerRadius: 12))
        .accessibilityElement(children: .combine)
    }

    private func total(_ title: String, _ icon: String, _ cost: Double, _ tokens: Double) -> some View {
        Card(title: title, icon: icon, height: 76) { Big(text: money(cost)); Note(text: "\(compact(tokens)) tokens") }
            .help(tr("What this would cost at API prices", "Lo que costaría a precios de la API"))
            .fixedSize(horizontal: false, vertical: true)
    }

    private var week: some View {
        let most = max(u.days.map(\.cost).max() ?? 0, 0.01)
        return VStack(alignment: .leading, spacing: 8) {
            Text(tr("Last 7 days, at API prices", "Últimos 7 días, a precio de API")).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary)
            HStack(alignment: .bottom, spacing: 8) {
                ForEach(u.days) { d in
                    VStack(spacing: 4) {
                        Text(d.cost >= 1 ? "$\(Int(d.cost.rounded()))" : "–").font(.system(size: 10).monospacedDigit()).foregroundStyle(.secondary)
                        UnevenRoundedRectangle(topLeadingRadius: 4, topTrailingRadius: 4)
                            .fill(Color.accent1.opacity(d.id == u.days.last?.id ? 1 : 0.55)).frame(height: max(2, 54 * d.cost / most))
                        Text(weekday(d.day)).font(.system(size: 10)).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            .frame(height: 88, alignment: .bottom)
        }
        .padding(10)
        .background(Color.card, in: .rect(cornerRadius: 12))
    }

    private func weekday(_ day: String) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f.date(from: day).map { date($0.timeIntervalSince1970 * 1000, "EEEEE") } ?? ""
    }
}

// MARK: Settings

struct SettingsView: View {
    @Bindable var model: Model
    var turn: (String, Bool) -> Void
    var quit: () -> Void
    @State private var atLogin = LoginItem.isOn
    @State private var loginError: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            BackButton(title: model.home == .claude ? "Claude" : "Mac") { model.section = model.home }
            group {
                row(tr("Open at login", "Abrir al iniciar sesión")) {
                    Toggle("", isOn: Binding(get: { atLogin }, set: setLogin)).toggleStyle(.switch).controlSize(.small).labelsHidden()
                }
                Divider()
                row(tr("Download updates automatically", "Descargar actualizaciones solas")) {
                    Toggle("", isOn: Bindable(Updater.shared).automatic).toggleStyle(.switch).controlSize(.small).labelsHidden()
                }
                note(tr("Installing them always waits for your click.", "Instalarlas siempre espera a tu clic."))
                if Updater.shared.waiting != nil {
                    Divider()
                    UpdateRow(updater: .shared)
                }
                if let loginError { Text(loginError).font(.system(size: 11)).foregroundStyle(Color.redS) }
            }
            group {
                page(tr("Customize the menu bar", "Personalizar la barra"), .bar)
                Divider()
                page(tr("Customize the panel", "Personalizar el panel"), .look)
            }
            group {
                part(tr("Mac resources", "Recursos del Mac"), "mac", model.parts.mac, only: !model.parts.claude)
                Divider()
                part(tr("Claude usage", "Uso de Claude"), "claude", model.parts.claude, only: !model.parts.mac)
                note(tr("Turned off, it stops measuring and keeps its history. One of the two stays on.",
                        "Al desactivarlo deja de medir y conserva su historial. Uno de los dos queda siempre activo."))
            }
            group {
                row(tr("Language", "Idioma")) {
                    Picker("", selection: Binding(get: { Language.shared.code }, set: { Language.shared.code = $0 })) {
                        Text("Español").tag("es")
                        Text("English").tag("en")
                    }
                    .pickerStyle(.segmented).controlSize(.small).labelsHidden().fixedSize()
                }
            }
            group {
                page(tr("About MonitorX", "Acerca de MonitorX"), .about)
                Divider()
                Button(action: quit) { row(tr("Quit MonitorX", "Cerrar MonitorX")) { Image(systemName: "xmark.circle").foregroundStyle(.secondary) } }
                    .buttonStyle(.plain)
                note(tr("The agent keeps measuring in the background.", "El agente sigue midiendo en segundo plano."))
            }
        }
        .font(.system(size: 13))
    }

    private func group(@ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 8, content: content)
            .padding(12).frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.card, in: .rect(cornerRadius: 12))
    }

    private func row(_ title: String, @ViewBuilder _ value: () -> some View) -> some View {
        HStack { Text(title); Spacer(); value() }.frame(minHeight: 20).contentShape(.rect)
    }

    private func page(_ title: String, _ section: Section) -> some View {
        Button { model.section = section } label: {
            row(title) { Image(systemName: "chevron.right").font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary) }
        }
        .buttonStyle(.plain)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }

    /// The only half that is on cannot be turned off.
    private func part(_ title: String, _ name: String, _ on: Bool, only: Bool) -> some View {
        row(title) {
            Toggle("", isOn: Binding(get: { on }, set: { turn(name, $0) })).toggleStyle(.switch).controlSize(.small).labelsHidden().disabled(on && only)
        }
    }

    private func setLogin(_ on: Bool) {
        loginError = LoginItem.set(on)
        atLogin = LoginItem.isOn
    }
}

// MARK: Panel

struct PanelView: View {
    @Bindable var model: Model
    /// Height available on the screen.
    var room: CGFloat = .infinity
    var open: (String) -> Void
    var start: () -> Void
    var turn: (String, Bool) -> Void
    var quit: () -> Void

    var body: some View {
        VStack(spacing: 10) {
            // Settings and its pages have only their way back.
            if model.section == .monitor || model.section == .claude { HStack(spacing: 4) {
                if model.parts.mac {
                    tab(.monitor, "Mac") { Pulse().stroke(style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round)).frame(width: 17, height: 13) }
                }
                if model.parts.claude { tab(.claude, "Claude") { Image(systemName: "sparkles").font(.system(size: 14)) } }
                Spacer()
                choice(.settings, on: false) {
                    Image(systemName: "gearshape.fill").font(.system(size: 14)).frame(width: 32)
                        .overlay(alignment: .topTrailing) {
                            if Updater.shared.waiting != nil { Circle().fill(Color.accent1).frame(width: 7, height: 7).offset(x: -3, y: -3) }
                        }
                }
                .help(tr("Settings", "Ajustes")).accessibilityLabel(tr("Settings", "Ajustes"))
            } }
            Capped(limit: room - (model.section == .monitor || model.section == .claude ? 110 : 64)) { ScrollView { content }.scrollIndicators(.never).scrollBounceBehavior(.basedOnSize) }
            if model.section == .monitor || model.section == .claude {
                Button { open(model.section == .claude ? "/claude/" : "/mac/") } label: {
                    Label(tr("Open the full dashboard", "Abrir el panel completo"), systemImage: "arrow.up.right")
                        .labelStyle(Tight()).font(.system(size: 13, weight: .medium))
                        .frame(maxWidth: .infinity).padding(.vertical, 8)
                        .background(Color.primary.opacity(0.1), in: .rect(cornerRadius: 10)).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .keyboardShortcut("o")
            }
        }
        .padding(12)
        .frame(width: model.section == .look && LookView.hasPreview(model) ? 340 + LookView.previewWidth + 10 : 340)
    }

    @ViewBuilder private var content: some View {
        if model.section == .settings {
            SettingsView(model: model, turn: turn, quit: quit)
        } else if model.section == .bar {
            BarView(model: model) { model.section = .settings }
        } else if model.section == .look {
            LookView(model: model) { model.section = .settings }
        } else if model.section == .about {
            AboutView(model: model) { model.section = .settings }
        } else if !model.running {
            VStack(spacing: 10) {
                Text(tr("The agent is not running", "El agente no está funcionando")).foregroundStyle(.secondary)
                Button(tr("Start it", "Iniciarlo"), action: start)
            }
            .frame(maxWidth: .infinity, minHeight: 200)
        } else if model.section == .monitor, let n = model.now {
            MonitorView(n: n, connection: model.connection, extras: model.extras, cards: model.cards.visible)
        } else if model.section == .claude, let u = model.usage {
            ClaudeView(u: u)
        } else if model.section == .claude, model.usageFailed {
            Text(tr("Could not read the usage", "No se pudo leer el uso")).foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 200)
        } else {
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 200)
        }
    }

    private func tab(_ s: Section, _ name: String, @ViewBuilder icon: () -> some View) -> some View {
        choice(s, on: model.section == s) {
            HStack(spacing: 6) { icon(); Text(name).font(.system(size: 13, weight: .semibold)) }.padding(.horizontal, 11)
        }
    }

    private func choice(_ s: Section, on: Bool, @ViewBuilder _ label: () -> some View) -> some View {
        Button { model.section = s } label: {
            label().foregroundStyle(on ? Color.primary : .secondary).frame(height: 28)
                .background(on ? Color.primary.opacity(0.12) : .clear, in: .rect(cornerRadius: 8)).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// The pulse of the app's icon.
struct Pulse: Shape {
    func path(in r: CGRect) -> Path {
        var p = Path()
        p.addLines([(0, 0.55), (0.25, 0.55), (0.42, 0.12), (0.62, 0.9), (0.76, 0.55), (1, 0.55)].map { CGPoint(x: r.minX + $0.0 * r.width, y: r.minY + $0.1 * r.height) })
        return p
    }
}
