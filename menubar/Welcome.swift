// The first launch: asks to open at login. macOS has no other permission for MonitorX to ask for.
import AppKit
import ServiceManagement

enum LoginItem {
    static var isOn: Bool { SMAppService.mainApp.status == .enabled }

    /// Returns what went wrong, if anything. macOS shows its own notice when it is turned on.
    static func set(_ on: Bool) -> String? {
        do { if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() } } catch {
            if SMAppService.mainApp.status != .requiresApproval { return error.localizedDescription }
        }
        guard on, SMAppService.mainApp.status == .requiresApproval else { return nil }
        SMAppService.openSystemSettingsLoginItems()
        return tr("Turn MonitorX on in the list that opened in System Settings.", "Activa MonitorX en la lista que se ha abierto en Ajustes del Sistema.")
    }
}

enum Welcome {
    private static let key = "welcomed"

    /// Opened from the installer window, or from where macOS isolates what was not moved: nothing
    /// started from there would survive.
    static var isInstalled: Bool {
        let readOnly = (try? Bundle.main.bundleURL.resourceValues(forKeys: [.volumeIsReadOnlyKey]))?.volumeIsReadOnly == true
        return !readOnly && !Bundle.main.bundlePath.contains("/AppTranslocation/")
    }

    static func askToInstall() {
        let a = NSAlert()
        a.messageText = tr("Move MonitorX to Applications", "Mueve MonitorX a Aplicaciones")
        a.informativeText = tr("Drag it to the Applications folder and open it from there.", "Arrástrala a la carpeta Aplicaciones y ábrela desde ahí.")
        a.addButton(withTitle: tr("OK", "Aceptar"))
        run(a)
    }

    /// Asks once, unless it is already on.
    static func askIfNew() {
        guard !UserDefaults.standard.bool(forKey: key), !LoginItem.isOn else { return }
        let yes = run(loginAlert()) == .alertFirstButtonReturn
        UserDefaults.standard.set(true, forKey: key)
        guard yes, let problem = LoginItem.set(true) else { return }
        let a = NSAlert()
        a.messageText = tr("One more step", "Falta un paso")
        a.informativeText = problem
        run(a)
    }

    static func loginAlert() -> NSAlert {
        let a = NSAlert()
        a.messageText = tr("Open MonitorX when you log in?", "¿Abrir MonitorX al iniciar sesión?")
        a.informativeText = tr(
            "It will run in the background and keep your history without gaps. It uses very little memory, and your data stays on this Mac.\n\nYou can change this in Settings.",
            "Funcionará en segundo plano y guardará tu historial sin huecos. Usa muy poca memoria y tus datos se quedan en este Mac.\n\nPuedes cambiarlo en Ajustes.")
        a.addButton(withTitle: tr("Open at Login", "Abrir al iniciar sesión"))
        a.addButton(withTitle: tr("Not Now", "Ahora no"))
        return a
    }

    @discardableResult private static func run(_ a: NSAlert) -> NSApplication.ModalResponse {
        NSApp.activate(ignoringOtherApps: true)
        return a.runModal()
    }
}
