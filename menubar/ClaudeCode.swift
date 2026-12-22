// The two steps that only the user can do: installing Claude Code and signing in to it.
import AppKit

enum ClaudeCode {
    static func openGuide() { NSWorkspace.shared.open(URL(string: "https://code.claude.com/docs/en/setup")!) }

    /// Opens a Terminal window where Claude Code asks for the account. MonitorX never sees it.
    static func signIn(_ command: String?) {
        guard let command else { return openGuide() }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("claude-sign-in.command")
        do {
            try signInScript(command).write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
            NSWorkspace.shared.open(file)
        } catch { openGuide() }
    }

    static func signInScript(_ command: String) -> String {
        let quoted = "'" + command.replacingOccurrences(of: "'", with: "'\\''") + "'"
        return "#!/bin/sh\nPATH=\"$(dirname \(quoted)):/opt/homebrew/bin:/usr/local/bin:$PATH\"\nexec \(quoted) auth login\n"
    }
}
