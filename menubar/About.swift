// What the app is, who made it, and its updates.
import AppKit
import SwiftUI

struct AboutView: View {
    var model: Model
    var back: () -> Void

    var body: some View {
        VStack(spacing: 8) {
            BackButton(action: back)
            VStack(spacing: 4) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 84, height: 84)
                Text("MonitorX").font(.system(size: 18, weight: .semibold))
                Text(tr("Version \(Updater.version)", "Versión \(Updater.version)")).font(.system(size: 11)).foregroundStyle(.secondary).textSelection(.enabled)
                Text(tr("Your Mac and your Claude Code use, from the menu bar.", "Tu Mac y tu uso de Claude Code, desde la barra de menús."))
                    .font(.system(size: 12)).foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.top, 4)
            }
            .padding(14).frame(maxWidth: .infinity).background(Color.card, in: .rect(cornerRadius: 12))

            UpdateRow(updater: .shared).padding(12).background(Color.card, in: .rect(cornerRadius: 12))

            VStack(alignment: .leading, spacing: 8) {
                row(tr("Agent", "Agente")) {
                    Label(model.running ? tr("Measuring", "Midiendo") : tr("Stopped", "Detenido"), systemImage: "circle.fill")
                        .labelStyle(Status(color: model.running ? .green1 : .redS))
                }
                if model.parts.mac, let n = model.now {
                    Divider()
                    row("Mac") { Text(n.model).foregroundStyle(.secondary) }
                    Divider()
                    row(tr("On for", "Encendido hace")) { Text(uptime(n.uptimeSec)).foregroundStyle(.secondary) }
                }
            }
            .padding(12).background(Color.card, in: .rect(cornerRadius: 12))

            VStack(alignment: .leading, spacing: 8) {
                HStack { Text(tr("Made by", "Hecha por")); Spacer(); Text("Daniel Ceban").foregroundStyle(.secondary) }.frame(minHeight: 20)
                Divider()
                StarLink()
                Divider()
                CoffeeLink()
            }
            .padding(12).background(Color.card, in: .rect(cornerRadius: 12))
        }
        .font(.system(size: 13))
    }

    private struct Status: LabelStyle {
        var color: Color
        func makeBody(configuration c: Configuration) -> some View {
            HStack(spacing: 5) { c.icon.font(.system(size: 7)).foregroundStyle(color); c.title.foregroundStyle(.secondary) }
        }
    }

    private func row(_ title: String, @ViewBuilder _ value: () -> some View) -> some View {
        HStack { Text(title); Spacer(); value() }.frame(minHeight: 20)
    }

    private func uptime(_ s: Double) -> String { let h = Int(s / 3600); return h >= 24 ? "\(h / 24) d \(h % 24) h" : "\(h) h" }
}

/// Whether there is a new version, and the button for the next step.
struct UpdateRow: View {
    var updater: Updater

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(tr("Updates", "Actualizaciones"))
                Text(status).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if let r = updater.waiting {
                    Link(tr("What's new", "Novedades"), destination: r.page).font(.system(size: 11))
                }
            }
            Spacer(minLength: 0)
            switch updater.state {
            case .checking, .downloading, .installing:
                ProgressView().controlSize(.small).frame(width: 30, height: 28)
            case .available(let r):
                Button(tr("Download", "Descargar")) { Task { await updater.download(r) } }
            case .failed:
                Button(tr("Try again", "Reintentar")) { Task { await updater.retry() } }
            case .ready:
                Button(tr("Install and restart", "Instalar y reiniciar")) { updater.install() }.buttonStyle(.borderedProminent)
            case .idle, .upToDate, .unpublished, .offline:
                Button { Task { await updater.check() } } label: {
                    Image(systemName: "arrow.clockwise").font(.system(size: 13, weight: .medium))
                        .frame(width: 30, height: 28).background(Color.primary.opacity(0.1), in: .rect(cornerRadius: 8)).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .help(tr("Check for updates", "Buscar actualizaciones")).accessibilityLabel(tr("Check for updates", "Buscar actualizaciones"))
            }
        }
    }

    private var status: String {
        switch updater.state {
        case .idle: tr("Click the arrow to check.", "Pulsa la flecha para buscar.")
        case .checking: tr("Checking…", "Buscando…")
        case .upToDate: tr("You have the latest version.", "Tienes la última versión.")
        case .unpublished: tr("No versions have been published yet.", "Todavía no hay versiones publicadas.")
        case .offline: tr("GitHub did not answer. Try again later.", "GitHub no ha respondido. Prueba más tarde.")
        case .available(let r): tr("Version \(r.version) is available.", "La versión \(r.version) está disponible.")
        case .downloading(let r): tr("Downloading version \(r.version)…", "Descargando la versión \(r.version)…")
        case .ready(let r): tr("Version \(r.version) is ready.", "La versión \(r.version) está lista.")
        case .installing: tr("Installing…", "Instalando…")
        case .failed(_, let why): why
        }
    }
}

/// The GitHub row: its star fills with GitHub's yellow under the pointer.
struct StarLink: View {
    @State var hover = false

    var body: some View {
        Link(destination: URL(string: "https://github.com/\(Updater.repository)")!) {
            HStack(spacing: 7) {
                Text("GitHub")
                Spacer()
                Text(Updater.repository).foregroundStyle(hover ? .primary : .secondary)
                ZStack {
                    Star().fill(hover ? Color.star : .clear)
                    Star().stroke(hover ? Color.star : .secondary, style: StrokeStyle(lineWidth: 1.6, lineJoin: .round))
                }
                .frame(width: 15, height: 15)
                .scaleEffect(hover ? 1.15 : 1).rotationEffect(.degrees(hover ? 72 : 0))
            }
            .frame(minHeight: 20).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { over in withAnimation(.spring(duration: 0.35, bounce: 0.4)) { hover = over } }
        .help(tr("Give it a star on GitHub", "Dale una estrella en GitHub"))
    }
}

/// Donations. The cup fills with color under the pointer, like the star above it.
struct CoffeeLink: View {
    @State var hover = false

    var body: some View {
        Link(destination: URL(string: "https://buymeacoffee.com/danielceban")!) {
            HStack(spacing: 7) {
                Text(tr("Support", "Apoyar"))
                Spacer()
                Text("Buy me a coffee").foregroundStyle(hover ? .primary : .secondary)
                Image(systemName: hover ? "cup.and.saucer.fill" : "cup.and.saucer").font(.system(size: 12, weight: .medium))
                    .foregroundStyle(hover ? Color.star : .secondary).frame(width: 15, height: 15)
                    .scaleEffect(hover ? 1.15 : 1).rotationEffect(.degrees(hover ? -10 : 0))
            }
            .frame(minHeight: 20).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { over in withAnimation(.spring(duration: 0.35, bounce: 0.4)) { hover = over } }
        .help(tr("Opens buymeacoffee.com", "Abre buymeacoffee.com"))
    }
}

/// A plump star with rounded points, like the one on GitHub.
struct Star: Shape {
    func path(in r: CGRect) -> Path {
        let corners = (0..<10).map { i in
            let angle = Double(i) * .pi / 5 - .pi / 2, radius = r.width / 2 * (i % 2 == 0 ? 1 : 0.53)
            return CGPoint(x: r.midX + radius * cos(angle), y: r.midY + radius * sin(angle))
        }
        var p = Path()
        p.move(to: CGPoint(x: (corners[9].x + corners[0].x) / 2, y: (corners[9].y + corners[0].y) / 2))
        for i in 0..<10 { p.addArc(tangent1End: corners[i], tangent2End: corners[(i + 1) % 10], radius: r.width * (i % 2 == 0 ? 0.07 : 0.03)) }
        p.closeSubpath()
        return p
    }
}

private extension Color {
    static let star = Color(red: 0.89, green: 0.70, blue: 0.25)
}
