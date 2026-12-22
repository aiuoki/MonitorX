// Finds, downloads and installs new versions, which are published as GitHub releases.
import AppKit
import CryptoKit
import Observation

/// A published version, as GitHub describes it.
struct Release: Decodable, Equatable {
    struct Asset: Decodable, Equatable {
        let name: String, url: URL, digest: String?
        enum CodingKeys: String, CodingKey { case name, digest, url = "browser_download_url" }
        /// The SHA-256 of the file, in hexadecimal.
        var sha256: String? { digest.flatMap { $0.hasPrefix("sha256:") ? String($0.dropFirst(7)).lowercased() : nil } }
    }
    let tag: String, page: URL, assets: [Asset]
    enum CodingKeys: String, CodingKey { case assets, tag = "tag_name", page = "html_url" }

    var version: String { tag.hasPrefix("v") ? String(tag.dropFirst()) : tag }
    /// Both installers carry the same app.
    var installer: Asset? { assets.first { $0.name == "MonitorX-en.dmg" } }

    /// Whether `a` comes after `b`. Anything but numbers and dots is never newer.
    static func isNewer(_ a: String, than b: String) -> Bool {
        func parts(_ s: String) -> [Int]? {
            let p = s.split(separator: ".", omittingEmptySubsequences: false).map { $0.allSatisfy(\.isASCII) ? Int($0) : nil }
            return p.contains { $0 == nil || $0! < 0 } ? nil : p.compactMap { $0 }
        }
        guard let a = parts(a), let b = parts(b) else { return false }
        for i in 0..<max(a.count, b.count) {
            let (x, y) = (i < a.count ? a[i] : 0, i < b.count ? b[i] : 0)
            if x != y { return x > y }
        }
        return false
    }
}

@Observable final class Updater {
    enum State: Equatable {
        case idle, checking, upToDate, unpublished, offline
        case available(Release), downloading(Release), ready(Release), installing(Release)
        case failed(Release, String)
    }
    struct Problem: Error { let text: String; init(_ text: String) { self.text = text } }

    static let shared = Updater()
    static let repository = "aiuoki/MonitorX"
    static let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
    private static let daily: TimeInterval = 86_400

    private(set) var state = State.idle
    /// Downloads new versions by itself. Installing always waits for a click, because it restarts the app.
    var automatic = UserDefaults.standard.bool(forKey: "autoUpdate") {
        didSet {
            UserDefaults.standard.set(automatic, forKey: "autoUpdate")
            if automatic, case .available(let r) = state { Task { await download(r) } }
        }
    }
    @ObservationIgnored private var lastCheck = Date.distantPast
    /// The new app, already checked, inside `folder`.
    @ObservationIgnored private var fresh: URL?
    @ObservationIgnored private var folder: URL?
    @ObservationIgnored private let session: URLSession = {
        let c = URLSessionConfiguration.ephemeral
        c.urlCache = nil
        c.timeoutIntervalForRequest = 20
        return URLSession(configuration: c)
    }()

    var waiting: Release? {
        switch state {
        case .available(let r), .downloading(let r), .ready(let r), .installing(let r), .failed(let r, _): r
        default: nil
        }
    }
    private var busy: Bool {
        switch state { case .checking, .downloading, .ready, .installing: true; default: false }
    }

    /// Called often; asks GitHub when the app opens and then once a day, or an hour after a failure.
    @MainActor func checkDaily() {
        guard !busy, Date().timeIntervalSince(lastCheck) > (state == .offline ? 3600 : Updater.daily) else { return }
        Task { await check() }
    }

    @MainActor func check() async {
        guard !busy else { return }
        lastCheck = Date()
        state = .checking
        // The variable is for tests, with a server on this Mac.
        let feed = ProcessInfo.processInfo.environment["MONITORX_FEED"] ?? "https://api.github.com/repos/\(Updater.repository)/releases/latest"
        var request = URLRequest(url: URL(string: feed)!)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        guard let (data, reply) = try? await session.data(for: request), let status = (reply as? HTTPURLResponse)?.statusCode else { return state = .offline }
        if status == 404 { return state = .unpublished }
        guard status == 200, let release = try? JSONDecoder().decode(Release.self, from: data) else { return state = .offline }
        guard Release.isNewer(release.version, than: Updater.version) else { return state = .upToDate }
        state = .available(release)
        if automatic { await download(release) }
    }

    /// Downloads the installer, checks it, and leaves the new app ready.
    @MainActor func download(_ release: Release) async {
        guard case .available = state else { return }
        state = .downloading(release)
        do {
            guard let asset = release.installer, let expected = asset.sha256 else { throw Problem(tr("The release has no installer.", "La versión no tiene instalador.")) }
            guard let (file, reply) = try? await session.download(from: asset.url), (reply as? HTTPURLResponse)?.statusCode == 200 else {
                throw Problem(tr("The download failed.", "La descarga ha fallado."))
            }
            (fresh, folder) = try await Task.detached { try Updater.unpack(file, sha256: expected, version: release.version) }.value
            state = .ready(release)
        } catch {
            state = .failed(release, (error as? Problem)?.text ?? error.localizedDescription)
        }
    }

    /// After a failure. The release may have been corrected since, so it is looked up again.
    @MainActor func retry() async {
        await check()
        if case .available(let r) = state { await download(r) }
    }

    /// Puts the new app in the place of this one and opens it.
    @MainActor func install() {
        guard case .ready(let release) = state, let fresh, let folder else { return }
        state = .installing(release)
        do {
            try Updater.swap(Bundle.main.bundleURL, for: fresh, release.version)
            try? FileManager.default.removeItem(at: folder)
            try Updater.reopen(Bundle.main.bundleURL)
            NSApp.terminate(nil)
        } catch {
            state = .failed(release, tr("MonitorX could not be replaced. Install it from GitHub.", "No se ha podido reemplazar MonitorX. Instálala desde GitHub."))
        }
    }

    // MARK: Steps

    /// Copies the app out of an installer into a new folder, after checking that the file is the published
    /// one and that the app is a whole MonitorX of that version.
    static func unpack(_ installer: URL, sha256: String, version: String) throws -> (URL, URL) {
        let damaged = Problem(tr("The download is damaged.", "La descarga está dañada."))
        let bytes = try Data(contentsOf: installer, options: .mappedIfSafe)
        guard SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == sha256 else { throw damaged }

        // Not in the temporary folder, which macOS empties by itself after a few days: an update can wait longer.
        let files = FileManager.default
        let folder = try files.url(for: .cachesDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            .appendingPathComponent((Bundle.main.bundleIdentifier ?? "MonitorX") + "/update")
        try? files.removeItem(at: folder)
        let disk = folder.appendingPathComponent("disk"), app = folder.appendingPathComponent("MonitorX.app")
        try files.createDirectory(at: disk, withIntermediateDirectories: true)
        do {
            // hdiutil goes by the extension, and downloads have none.
            let image = folder.appendingPathComponent("MonitorX.dmg")
            try files.moveItem(at: installer, to: image)
            guard run("/usr/bin/hdiutil", "attach", "-quiet", "-nobrowse", "-noautoopen", "-readonly", "-mountpoint", disk.path, image.path) else { throw damaged }
            defer { run("/usr/bin/hdiutil", "detach", "-quiet", "-force", disk.path) }
            guard run("/usr/bin/ditto", disk.appendingPathComponent("MonitorX.app").path, app.path), isWhole(app, version) else { throw damaged }
        } catch {
            try? files.removeItem(at: folder)
            throw error
        }
        return (app, folder)
    }

    /// Whether it is this app, of that version, with every file as it was signed.
    static func isWhole(_ app: URL, _ version: String) -> Bool {
        let info = NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))
        return info?["CFBundleIdentifier"] as? String == Bundle.main.bundleIdentifier && info?["CFBundleShortVersionString"] as? String == version
            && run("/usr/bin/codesign", "--verify", "--deep", "--strict", app.path)
    }

    /// Puts `new` in the place of `old`. If anything fails, `old` stays where it was.
    static func swap(_ old: URL, for new: URL, _ version: String) throws {
        // Copied next to it and checked again, because it may have waited for days. Then both change places in one step.
        let next = old.deletingLastPathComponent().appendingPathComponent(".MonitorX-new-\(getpid()).app")
        defer { try? FileManager.default.removeItem(at: next) }
        guard run("/usr/bin/ditto", new.path, next.path), isWhole(next, version) else { throw CocoaError(.fileReadCorruptFile) }
        guard renamex_np(next.path, old.path, UInt32(RENAME_SWAP)) == 0 else { throw CocoaError(.fileWriteUnknown) }
    }

    /// Opens the app once this copy of it has ended.
    private static func reopen(_ app: URL) throws {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", "while /bin/kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.2; done; exec /usr/bin/open \"$2\"", "sh", String(getpid()), app.path]
        try p.run()
    }

    @discardableResult private static func run(_ command: String, _ arguments: String...) -> Bool {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: command)
        p.arguments = arguments
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return false }
        p.waitUntilExit()
        return p.terminationStatus == 0
    }
}
