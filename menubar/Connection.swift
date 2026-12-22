// How this Mac is connected: the kind of network and its two addresses.
import Foundation
import Network
import SystemConfiguration

struct Connection: Equatable {
    enum Kind: Equatable {
        case wifi, ethernet, shared, vpn, other(String)
        var label: String {
            switch self {
            case .wifi: "Wi-Fi"
            case .ethernet: "Ethernet"
            case .shared: tr("Shared data", "Datos compartidos")
            case .vpn: "VPN"
            case .other(let name): name
            }
        }
        var icon: String {
            switch self {
            case .wifi: "wifi"
            case .shared: "personalhotspot"
            case .vpn: "lock.shield"
            case .ethernet, .other: "cable.connector"
            }
        }
    }
    let interface: String, kind: Kind, privateIP: String?
    var publicIP: String?

    /// The connection in use now, without its public address.
    static func current() -> Connection? {
        func state(_ key: String) -> [String: Any]? { SCDynamicStoreCopyValue(nil, "State:/Network/\(key)" as CFString) as? [String: Any] }
        guard let name = (state("Global/IPv4") ?? state("Global/IPv6"))?["PrimaryInterface"] as? String else { return nil }
        let ip = (state("Interface/\(name)/IPv4")?["Addresses"] as? [String])?.first
        return Connection(interface: name, kind: kind(name), privateIP: ip)
    }

    private static func kind(_ name: String) -> Kind {
        if ["utun", "ppp", "ipsec"].contains(where: name.hasPrefix) { return .vpn }
        let all = SCNetworkInterfaceCopyAll() as? [SCNetworkInterface] ?? []
        let found = all.first { SCNetworkInterfaceGetBSDName($0) as String? == name }
        let title = found.flatMap { SCNetworkInterfaceGetLocalizedDisplayName($0) as String? } ?? name
        // macOS marks the Wi-Fi of a phone as expensive; by cable the phone has its own interface.
        if title.contains("iPhone") || title.contains("iPad") || path.currentPath.isExpensive { return .shared }
        switch found.flatMap({ SCNetworkInterfaceGetInterfaceType($0) }) {
        case kSCNetworkInterfaceTypeIEEE80211: return .wifi
        case kSCNetworkInterfaceTypeEthernet: return .ethernet
        default: return .other(title)
        }
    }

    private static let path: NWPathMonitor = {
        let m = NWPathMonitor()
        m.start(queue: .global(qos: .utility))
        return m
    }()
}

/// Asks api.ipify.org for the public address, which only a server outside can see. Nothing else is sent.
final class PublicIP {
    private var address: String?, network: Connection?, next = Date.distantPast
    private let session: URLSession = {
        let c = URLSessionConfiguration.ephemeral
        c.timeoutIntervalForRequest = 10
        return URLSession(configuration: c)
    }()

    /// `now` with its public address if known. Asks again after a change of network or 10 minutes.
    func fill(_ now: Connection?, _ changed: @escaping () -> Void) -> Connection? {
        if now != network { (network, address, next) = (now, nil, .distantPast) }
        guard var filled = now else { return nil }
        filled.publicIP = address
        if Date() >= next {
            next = Date(timeIntervalSinceNow: 30) // the next try if this one fails
            session.dataTask(with: URL(string: "https://api.ipify.org")!) { [weak self] data, _, _ in
                let text = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                DispatchQueue.main.async {
                    guard let self, self.network == now, IPv4Address(text) != nil else { return }
                    (self.address, self.next) = (text, Date(timeIntervalSinceNow: 600))
                    changed()
                }
            }.resume()
        }
        return filled
    }
}
